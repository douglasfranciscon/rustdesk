//! CUSTOM BRANDING: the support queue (Douglas, 18/12/2026; plan in 6_FilaDeSuporte.md
//! in the private repository). The client asks for support from the app and waits in
//! its brand's queue; the brand's attendants take the requests from theirs. Contract
//! fixed with the apiGDe tab on 18/12/2026:
//!
//! - only brand builds on Windows, never the default build nor the support copy, show
//!   "Pedir suporte", and only while the heartbeat reply carries "fila": {"ativa":
//!   true} (the brand turned its queue on in the portal);
//! - POST /api/fila/pedido {id, uuid, resumo} -> {pedido, situacao, posicao,
//!   disponivel}, the same open request when one already exists;
//!   POST /api/fila/cancelar {id, uuid, pedido, motivo: cancelou|fechou}. Errors come
//!   as {"error": CODE} in the body, which is all post_request hands back;
//! - while a window shows an open request, every heartbeat carries "fila_pedido" and
//!   goes at the session pace; a heartbeat without it tells the API the client gave up
//!   (closed the app, or the app died), and the request ends as "desistente";
//! - the reply's "fila"."pedido" {id, situacao, posicao, disponivel, atendente} is what
//!   the window shows.
//!
//! This runs in the process that sends the heartbeat. The windows (Flutter and Sciter)
//! reach it over IPC, names "br-fila*" in ipc.rs, and ask for the state every few
//! seconds while they are open: that is how this side knows a window is open.

use hbb_common::{bail, config::Config, ResultType};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const ROUTE_PEDIDO: &str = "/api/fila/pedido";
const ROUTE_CANCELAR: &str = "/api/fila/cancelar";
/// The API refuses longer; cut here so the client never gets that refusal.
const MAX_RESUMO: usize = 250;
/// A window that asked for the state this recently is still open.
const WINDOW_ALIVE: Duration = Duration::from_secs(20);
/// A heartbeat already on its way when the request was made answers without it;
/// the request just made is kept that long.
const FRESH: Duration = Duration::from_secs(30);
const OPEN: [&str; 2] = ["aguardando", "em_atendimento"];

#[derive(Default)]
struct State {
    ativa: bool,
    pedido: Option<Value>,
    pedido_at: Option<Instant>,
    erro: String,
    window_seen: Option<Instant>,
}

lazy_static::lazy_static! {
    static ref STATE: Mutex<State> = Default::default();
}

pub fn enabled() -> bool {
    cfg!(windows) && !crate::brand::BRAND_FOLDER.is_empty() && !crate::common::is_support_copy()
}

/// The id of the request while it is still waiting or being taken.
fn open_id(pedido: &Option<Value>) -> Option<Value> {
    let p = pedido.as_ref()?;
    if !OPEN.contains(&p.get("situacao")?.as_str()?) {
        return None;
    }
    match p.get("id")? {
        Value::String(s) if !s.is_empty() => Some(json!(s)),
        Value::Number(n) => Some(json!(n)),
        _ => None,
    }
}

/// The "fila_pedido" of the next heartbeat: the open request, while a window shows it.
pub fn heartbeat_field() -> Option<Value> {
    if !enabled() {
        return None;
    }
    let st = STATE.lock().unwrap();
    if !st.window_seen.map(|t| t.elapsed() < WINDOW_ALIVE).unwrap_or(false) {
        return None;
    }
    open_id(&st.pedido)
}

/// The "fila" of a heartbeat reply, None when the reply has no such key (the brand's
/// queue is off, or an older API).
pub fn handle_reply(fila: Option<Value>) {
    if !enabled() {
        return;
    }
    let mut st = STATE.lock().unwrap();
    st.ativa = fila.as_ref().and_then(|f| f.get("ativa")).and_then(Value::as_bool) == Some(true);
    let pedido = fila
        .and_then(|mut f| f.get_mut("pedido").map(Value::take))
        .filter(Value::is_object);
    if pedido.is_none() && st.pedido_at.map(|t| t.elapsed() < FRESH).unwrap_or(false) {
        return;
    }
    st.pedido = pedido;
}

/// What the windows show, as JSON: {"ativa", "pedido", "erro"}. Asking counts as a
/// window being open.
pub fn state_json() -> String {
    let mut st = STATE.lock().unwrap();
    st.window_seen = Some(Instant::now());
    json!({
        "ativa": enabled() && st.ativa,
        "pedido": st.pedido.clone().unwrap_or(Value::Null),
        "erro": st.erro,
    })
    .to_string()
}

/// Puts this machine in its brand's queue. Answers with the state, as state_json.
pub async fn pedir(resumo: String) -> String {
    if !enabled() {
        return state_json();
    }
    STATE.lock().unwrap().erro.clear();
    let resumo: String = resumo
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_RESUMO)
        .collect();
    let reply = post(ROUTE_PEDIDO, json!({ "resumo": resumo })).await;
    {
        let mut st = STATE.lock().unwrap();
        match reply {
            Ok(r) if r.get("pedido").is_some() => {
                st.pedido = Some(json!({
                    "id": r["pedido"],
                    "situacao": r.get("situacao").cloned().unwrap_or(json!("aguardando")),
                    "posicao": r.get("posicao").cloned().unwrap_or(Value::Null),
                    "disponivel": r.get("disponivel").cloned().unwrap_or(Value::Null),
                }));
                st.pedido_at = Some(Instant::now());
            }
            Ok(r) => st.erro = error_code(&r),
            Err(err) => {
                hbb_common::log::info!("support request failed: {}", err);
                st.erro = "SEM_CONEXAO".to_owned();
            }
        }
    }
    state_json()
}

/// Takes this machine out of the queue: "cancelou" from the button, "fechou" when the
/// window is closed. Answers with the state, as state_json.
pub async fn cancelar(motivo: String) -> String {
    let motivo = if motivo == "fechou" { "fechou" } else { "cancelou" };
    let id = open_id(&STATE.lock().unwrap().pedido);
    if let Some(id) = id {
        STATE.lock().unwrap().erro.clear();
        let reply = post(ROUTE_CANCELAR, json!({ "pedido": id, "motivo": motivo })).await;
        let mut st = STATE.lock().unwrap();
        match reply {
            Ok(r) if r.get("error").is_none() => {
                st.pedido = None;
                st.pedido_at = None;
            }
            Ok(r) => st.erro = error_code(&r),
            Err(err) => {
                hbb_common::log::info!("support request not cancelled: {}", err);
                st.erro = "SEM_CONEXAO".to_owned();
            }
        }
    }
    state_json()
}

fn error_code(reply: &Value) -> String {
    reply
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or("ERRO")
        .chars()
        .take(60)
        .collect()
}

async fn post(route: &str, mut body: Value) -> ResultType<Value> {
    let api = crate::common::get_api_server(
        Config::get_option("api-server"),
        Config::get_option("custom-rendezvous-server"),
    );
    if api.is_empty() || crate::is_public(&api) {
        bail!("no API server");
    }
    body["id"] = json!(Config::get_id());
    body["uuid"] = json!(crate::encode64(hbb_common::get_uuid()));
    let reply = crate::post_request(format!("{api}{route}"), body.to_string(), "").await?;
    Ok(serde_json::from_str(&reply)?)
}
