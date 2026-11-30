//! Connect 入口(`POST /rs_red.<Service>/<Method>`、本文は JSON)。
//!
//! 旧REST(`/api/...`)は外部へ公開せず(404)、ここで Connect の呼び出しを
//! 内部のハンドラー経路へ写して実行する。パスに入っていた ID は本文の
//! フィールド(例 `{"id": 3}`)で受け、一覧の絞り込み(`project_id`・`status`)
//! も本文で受ける。`Authorization: Bearer` はそのまま転送する。
//! 版(`v1`)は付けない(Versionless)。

use poem::http::{Method, StatusCode};
use poem::{Endpoint, IntoResponse, Request, Response};

/// (Connect の名前, 内部の HTTP メソッド, 内部のパス。`{名前}` は本文から取る)
const TABLE: &[(&str, Method, &str)] = &[
    ("Auth/RequestOtp", Method::POST, "/api/auth/request-otp"),
    ("Auth/VerifyOtp", Method::POST, "/api/auth/verify-otp"),
    ("Auth/Logout", Method::POST, "/api/auth/logout"),
    ("Accounts/List", Method::GET, "/api/accounts"),
    ("Accounts/Add", Method::POST, "/api/accounts"),
    ("Accounts/RequestAccess", Method::POST, "/api/accounts/request"),
    ("Accounts/ListRequests", Method::GET, "/api/accounts/requests"),
    ("Accounts/DecideRequest", Method::POST, "/api/accounts/requests/{id}/decide"),
    ("Projects/List", Method::GET, "/api/projects"),
    ("Projects/Create", Method::POST, "/api/projects"),
    ("Projects/Get", Method::GET, "/api/projects/{id}"),
    ("Projects/Update", Method::PUT, "/api/projects/{id}"),
    ("Projects/Delete", Method::DELETE, "/api/projects/{id}"),
    ("Projects/ListChildren", Method::GET, "/api/projects/{id}/children"),
    ("Tickets/List", Method::GET, "/api/tickets"),
    ("Tickets/Create", Method::POST, "/api/tickets"),
    ("Tickets/Get", Method::GET, "/api/tickets/{id}"),
    ("Tickets/Update", Method::PUT, "/api/tickets/{id}"),
    ("Comments/List", Method::GET, "/api/tickets/{id}/comments"),
    ("Comments/Create", Method::POST, "/api/tickets/{id}/comments"),
    ("Comments/Delete", Method::DELETE, "/api/comments/{id}"),
    ("Wiki/List", Method::GET, "/api/projects/{id}/wiki"),
    ("Wiki/Create", Method::POST, "/api/projects/{id}/wiki"),
    ("Wiki/Get", Method::GET, "/api/wiki/{id}"),
    ("Wiki/Update", Method::PUT, "/api/wiki/{id}"),
    ("Wiki/Delete", Method::DELETE, "/api/wiki/{id}"),
];

const MAX_BODY: usize = 1 << 20;

pub struct ConnectGate<E>(pub E);

fn scalar(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn pct(s: &str) -> String {
    let mut o = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

fn plain(status: StatusCode, msg: &str) -> Response {
    Response::builder().status(status).body(msg.to_string())
}

impl<E: Endpoint> Endpoint for ConnectGate<E> {
    type Output = Response;

    async fn call(&self, mut req: Request) -> poem::Result<Response> {
        let path = req.uri().path().to_string();
        // 旧REST経路は外部に出さない。
        if path == "/api" || path.starts_with("/api/") {
            return Ok(plain(StatusCode::NOT_FOUND, "not found"));
        }
        let Some(name) = path.strip_prefix("/rs_red.") else {
            return Ok(self.0.call(req).await?.into_response());
        };
        let Some((_, method, template)) = TABLE.iter().find(|(n, _, _)| *n == name) else {
            return Ok(plain(StatusCode::NOT_FOUND, "not found"));
        };
        if req.method() != Method::POST {
            return Ok(plain(StatusCode::METHOD_NOT_ALLOWED, "use POST"));
        }
        let auth = req.headers().get("authorization").cloned();
        let bytes = match req.take_body().into_bytes_limit(MAX_BODY).await {
            Ok(b) => b,
            Err(_) => return Ok(plain(StatusCode::PAYLOAD_TOO_LARGE, "body too large")),
        };
        let mut obj: serde_json::Map<String, serde_json::Value> = if bytes.iter().all(|b| b.is_ascii_whitespace()) {
            serde_json::Map::new()
        } else {
            match serde_json::from_slice::<serde_json::Value>(&bytes) {
                Ok(serde_json::Value::Object(m)) => m,
                _ => return Ok(plain(StatusCode::BAD_REQUEST, "body must be a JSON object")),
            }
        };
        // パスの {id} を本文から取り出す。
        let mut inner_path = template.to_string();
        if inner_path.contains("{id}") {
            let Some(id) = obj.remove("id").as_ref().and_then(scalar) else {
                return Ok(plain(StatusCode::BAD_REQUEST, "missing id"));
            };
            inner_path = inner_path.replace("{id}", &pct(&id));
        }
        let (uri, body) = if *method == Method::GET || *method == Method::DELETE {
            let q: Vec<String> = obj.iter().filter_map(|(k, v)| scalar(v).map(|s| format!("{}={}", pct(k), pct(&s)))).collect();
            let uri = if q.is_empty() { inner_path } else { format!("{inner_path}?{}", q.join("&")) };
            (uri, Vec::new())
        } else {
            (inner_path, serde_json::to_vec(&serde_json::Value::Object(obj)).unwrap_or_default())
        };
        let mut b = Request::builder().method(method.clone()).uri(uri.parse::<poem::http::Uri>().map_err(|_| poem::Error::from_status(StatusCode::BAD_REQUEST))?);
        if let Some(a) = auth {
            b = b.header("authorization", a);
        }
        let inner_req = b.content_type("application/json").body(body);
        Ok(self.0.call(inner_req).await?.into_response())
    }
}
