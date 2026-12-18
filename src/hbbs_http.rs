use hbb_common::ResultType;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

#[cfg(feature = "flutter")]
pub mod account;
// CUSTOM BRANDING: alerts from the portal shown on the machine's screen.
#[cfg(not(target_os = "ios"))]
pub mod alerts;
// CUSTOM BRANDING: the machine registers itself in its brand's catalog.
#[cfg(not(target_os = "ios"))]
pub mod catalog;
pub mod downloader;
// CUSTOM BRANDING: the support queue ("Pedir suporte").
#[cfg(not(target_os = "ios"))]
pub mod fila;
mod http_client;
// CUSTOM BRANDING: the machine's status and inventory, shown in the portal.
#[cfg(not(target_os = "ios"))]
pub mod inventory;
// CUSTOM BRANDING: how often the heartbeat goes out, set by the API.
#[cfg(not(target_os = "ios"))]
pub mod pace;
pub mod record_upload;
// CUSTOM BRANDING: remote update asked by the API in the heartbeat's reply.
#[cfg(windows)]
pub mod remote_update;
pub mod sync;
pub use http_client::{
    create_http_client_async, create_http_client_async_with_url_strict,
    create_http_client_with_url, create_http_client_with_url_strict, get_url_for_tls,
};

#[derive(Debug)]
pub enum HbbHttpResponse<T> {
    ErrorFormat,
    Error(String),
    DataTypeFormat,
    Data(T),
}

impl<T: DeserializeOwned> HbbHttpResponse<T> {
    pub fn parse(body: &str) -> ResultType<Self> {
        let map = serde_json::from_str::<Map<String, Value>>(body)?;
        if let Some(error) = map.get("error") {
            if let Some(err) = error.as_str() {
                Ok(Self::Error(err.to_owned()))
            } else {
                Ok(Self::ErrorFormat)
            }
        } else {
            match serde_json::from_value(Value::Object(map)) {
                Ok(v) => Ok(Self::Data(v)),
                Err(_) => Ok(Self::DataTypeFormat),
            }
        }
    }
}
