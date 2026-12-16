//! Reachability probe sender (K0 measurement): a fixture user sends numbered single-chat probes
//! to a target user on the isolated local stack (`scripts/live_stack.py`), one JSON line per probe.
//! The device collector (`scripts/reach/device.py`) finds the probes in posted notifications and
//! `scripts/reach/report.py` joins both files.
//!
//! ```sh
//! eval "$(python3 scripts/live_stack.py env)"
//! RUSTC_WRAPPER= cargo run -j 2 --example reach_probe_sender -- \
//!     --target <user> --count 144 --interval-ms 600000 --out probes.jsonl
//! ```
//!
//! Each probe's text is `probe#<n> sent=<client ms>`; a line is
//! `{"n","client_msg_id","sent_ms","server_ms","seq"}` after the persisted server ACK, or
//! `{"n","client_msg_id","sent_ms","error"}`. Probes go out at a fixed rate from the first send.
//!
//! `--listen` logs in as `--target` instead (another device of that user) and writes one
//! `{"kind":"notification","n","sent_ms","posted_ms","source":"engine"}` line per probe received,
//! until `--count` probes or `count * interval + 60 s`. Use it for a host-side check of the stack
//! only: an online second device of the measured user changes the phone's push decision.
//!
//! Reads `LIVE_SMOKE_CORE_API`, `LIVE_SMOKE_WS_A` (listener), `LIVE_SMOKE_WS_B` (sender),
//! `LIVE_SMOKE_APP` and `LIVE_SMOKE_DIR` (token exchange credential, see `common/dev_token.rs`).

#[path = "common/dev_token.rs"]
mod dev_token;

#[path = "common/send_confirmation.rs"]
mod send_confirmation;

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Write};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use flare_im_core_engine::SdkConfigOverlay;
use flare_im_core_engine::content::message_elem::Elem;
use flare_im_core_engine::model::conversation::ConversationType;
use flare_im_core_engine::model::message::send_ack;
use flare_im_core_engine::prelude::*;
use flare_im_core_engine::storage::in_memory_im_provider;
use send_confirmation::SendConfirmation;
use serde_json::{Value, json};
use tokio::sync::mpsc;

type AnyResult<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const USAGE: &str = "usage: reach_probe_sender --target <user> [--count 144] [--interval-ms 600000] \
[--sender reach-probe-sender] [--out <file>] [--listen]";

struct Args {
    target: String,
    sender: String,
    count: u64,
    interval: Duration,
    out: Option<String>,
    listen: bool,
}

fn parse_args() -> AnyResult<Args> {
    let mut args = Args {
        target: String::new(),
        sender: "reach-probe-sender".into(),
        count: 144,
        interval: Duration::from_secs(600),
        out: None,
        listen: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{flag} needs a value"));
        match flag.as_str() {
            "--target" => args.target = value()?,
            "--sender" => args.sender = value()?,
            "--count" => args.count = value()?.parse()?,
            "--interval-ms" => args.interval = Duration::from_millis(value()?.parse()?),
            "--out" => args.out = Some(value()?),
            "--listen" => args.listen = true,
            "--help" | "-h" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument {other}\n{USAGE}").into()),
        }
    }
    if args.target.is_empty() || args.count == 0 {
        return Err(format!("--target and a positive --count are required\n{USAGE}").into());
    }
    Ok(args)
}

fn env(name: &str) -> AnyResult<String> {
    std::env::var(name).map_err(|_| {
        format!("{name} is not set: eval \"$(python3 scripts/live_stack.py env)\" first").into()
    })
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

/// Init, real token exchange, login and wait for the link, like the reachability acceptance clients.
async fn online(user: &str, device: &str, ws: String) -> AnyResult<(IMClient, ConnectedApis)> {
    let app = env("LIVE_SMOKE_APP")?;
    let client = IMClient::new();
    let overlay = SdkConfigOverlay {
        data_url: Some(std::env::temp_dir().join(device).display().to_string()),
        endpoints: Some(CoreEndpoints {
            base_url: env("LIVE_SMOKE_CORE_API")?,
            websocket_url: ws,
            quic_url: None,
            media_base_url: None,
            service_base_urls: Default::default(),
        }),
        app_id: Some(app.clone()),
        device_id: Some(device.to_owned()),
        ..Default::default()
    };
    client
        .init(Some("development".into()), Some(overlay))
        .await?;
    let token = dev_token::exchange(&app, user, Some(device)).await?;
    let apis = client
        .login(
            user,
            Some(&token),
            LoginDbKind::provided(in_memory_im_provider()),
            |_, _| {},
        )
        .await?;
    let started = Instant::now();
    while client.connection_status().await.phase != ConnectionPhase::Online {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("{user} not online within 30 s").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok((client, apis))
}

/// `probe#<n> sent=<ms>` anywhere in the text.
fn parse_probe(text: &str) -> Option<(u64, i64)> {
    let rest = &text[text.find("probe#")? + "probe#".len()..];
    let (n, rest) = rest.split_once(" sent=")?;
    let sent: String = rest.chars().take_while(char::is_ascii_digit).collect();
    Some((n.parse().ok()?, sent.parse().ok()?))
}

async fn send_probe(
    client: &IMClient,
    apis: &ConnectedApis,
    conversation: &str,
    n: u64,
) -> AnyResult<Value> {
    let sent_ms = now_ms();
    let draft = apis
        .message_build_api
        .create_text(
            conversation,
            &format!("probe#{n} sent={sent_ms}"),
            false,
            &[],
        )
        .await?;
    let id = draft.client_msg_id.clone();
    let confirmation = SendConfirmation::observe(client, &id)?;
    let acked = match apis.message_api.send(draft).await {
        Ok(_) => confirmation.wait().await.map_err(|e| e.to_string()),
        Err(error) => Err(error.to_string()),
    };
    Ok(match acked {
        Ok(ack) => {
            let Some(send_ack::Result::Accepted(accepted)) = ack.result else {
                unreachable!("persisted confirmation carries an accepted result")
            };
            json!({ "n": n, "client_msg_id": id, "sent_ms": sent_ms,
                    "server_ms": accepted.server_time, "seq": accepted.conversation_seq })
        }
        Err(error) => json!({ "n": n, "client_msg_id": id, "sent_ms": sent_ms, "error": error }),
    })
}

async fn send(args: &Args, out: &mut dyn Write) -> AnyResult<()> {
    let device = format!("{}-{}", args.sender, now_ms());
    let (client, apis) = online(&args.sender, &device, env("LIVE_SMOKE_WS_B")?).await?;
    let conversation = apis
        .conversation_api
        .get_or_create(&args.target, &ConversationType::Single)
        .await?
        .conversation_id;
    let started = Instant::now();
    for n in 1..=args.count {
        let due = started + args.interval * (n - 1) as u32;
        tokio::time::sleep_until(due.into()).await;
        let line = send_probe(&client, &apis, &conversation, n).await?;
        writeln!(out, "{line}")?;
        out.flush()?;
    }
    Ok(())
}

async fn listen(args: &Args, out: &mut dyn Write) -> AnyResult<()> {
    let started_ms = now_ms();
    let device = format!("reach-probe-listener-{started_ms}");
    let (client, _apis) = online(&args.target, &device, env("LIVE_SMOKE_WS_A")?).await?;
    let (tx, mut rx) = mpsc::unbounded_channel();
    let _subscription = client.on_message_batch(move |messages| {
        for message in messages {
            let text = match message.content.as_ref() {
                Some(Elem::Text(text)) => text.text.clone(),
                _ => message.text_preview.clone(),
            };
            let _ = tx.send((now_ms(), text));
        }
    })?;
    let deadline = Instant::now() + args.interval * args.count as u32 + Duration::from_secs(60);
    let mut seen = HashSet::new();
    while (seen.len() as u64) < args.count {
        let Ok(Some((posted_ms, text))) = tokio::time::timeout_at(deadline.into(), rx.recv()).await
        else {
            break;
        };
        // Older probes of the same conversation can arrive with the history sync.
        let Some((n, sent_ms)) = parse_probe(&text).filter(|(_, sent)| *sent >= started_ms) else {
            continue;
        };
        if seen.insert((n, sent_ms)) {
            let line = json!({ "kind": "notification", "n": n, "sent_ms": sent_ms,
                               "posted_ms": posted_ms, "source": "engine" });
            writeln!(out, "{line}")?;
            out.flush()?;
        }
    }
    eprintln!("listener saw {} of {} probes", seen.len(), args.count);
    Ok(())
}

#[tokio::main]
async fn main() -> AnyResult<()> {
    let args = parse_args()?;
    let mut out: Box<dyn Write> = match &args.out {
        Some(path) => Box::new(File::create(path)?),
        None => Box::new(io::stdout()),
    };
    if args.listen {
        listen(&args, &mut out).await
    } else {
        send(&args, &mut out).await
    }
}

#[cfg(test)]
mod tests {
    use super::parse_probe;

    #[test]
    fn probe_text_is_found_inside_a_preview() {
        assert_eq!(
            parse_probe("probe#3 sent=1700000000123"),
            Some((3, 1700000000123))
        );
        assert_eq!(parse_probe("Alice: probe#12 sent=17 more"), Some((12, 17)));
        assert_eq!(parse_probe("probe#x sent=1"), None);
        assert_eq!(parse_probe("hello"), None);
    }
}
