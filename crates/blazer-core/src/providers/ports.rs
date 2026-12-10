//! Kill Port: the processes listening on network ports, searchable by port,
//! process name or PID, and killed with one key.
//!
//! Sockets come from the kernel's process table through `libproc` (the
//! `listeners` crate, 3–20 ms) rather than by running `lsof` (~100 ms). That
//! is too slow for a keystroke on the main thread, so a query serves the
//! current list and, when it is older than `refresh_after_ms` (or a kill
//! made it wrong), reads it again in the background: never on a timer.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use arc_swap::ArcSwap;
use listeners::{Listener, Protocol, SocketState};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;

use crate::config::PortsConfig;
use crate::model::{Action, Effect, Icon, Item, Outcome};
use crate::provider::{
    Host, Placement, Provider, ProviderError, ProviderInfo, Scope, Sink, Snapshot,
};
use crate::query::{Haystack, Query};
use crate::refresh::Refresher;

pub const ID: &str = "ports";
const KILL: &str = "kill";
const FORCE_KILL: &str = "force-kill";
const COPY_PID: &str = "copy-pid";
const KILL_TITLE: &str = "Kill Process";
const FORCE_KILL_TITLE: &str = "Force Kill Process";
const COPY_PID_TITLE: &str = "Copy PID";

/// One process listening on one port (all its addresses merged).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub port: u16,
    pub protocol: &'static str,
    pub pid: u32,
    pub name: String,
    /// Executable path.
    pub path: String,
    /// Bound addresses, sorted (`127.0.0.1`, `::1`).
    pub addresses: Vec<String>,
}

impl Port {
    /// The `.app` bundle the executable lives in, for its icon.
    fn app_bundle(&self) -> Option<&str> {
        self.path
            .find(".app/")
            .map(|end| &self.path[..end + ".app".len()])
    }
}

/// Listening sockets grouped per (port, protocol, process), sorted by port.
pub fn group(listeners: impl IntoIterator<Item = Listener>, include_udp: bool) -> Vec<Port> {
    let mut ports: BTreeMap<(u16, &'static str, u32), Port> = BTreeMap::new();
    for listener in listeners {
        let protocol = match (listener.protocol, listener.state) {
            (Protocol::TCP, SocketState::Listen) => "TCP",
            (Protocol::UDP, _) if include_udp => "UDP",
            _ => continue,
        };
        let port = listener.socket.port();
        let process = listener.process;
        let entry = ports
            .entry((port, protocol, process.pid))
            .or_insert_with(|| Port {
                port,
                protocol,
                pid: process.pid,
                name: process.name,
                path: process.path,
                addresses: Vec::new(),
            });
        let address = listener.socket.ip().to_string();
        if !entry.addresses.contains(&address) {
            entry.addresses.push(address);
        }
    }
    let mut ports: Vec<Port> = ports.into_values().collect();
    for port in &mut ports {
        port.addresses.sort();
    }
    ports
}

/// `{port}`, `{name}`, `{pid}`, `{protocol}` and `{address}` filled in.
fn render(format: &str, port: &Port) -> String {
    format
        .replace("{port}", &port.port.to_string())
        .replace("{name}", &port.name)
        .replace("{pid}", &port.pid.to_string())
        .replace("{protocol}", port.protocol)
        .replace("{address}", &port.addresses.join(", "))
}

struct Entry {
    key: String,
    port: Port,
    fields: [(Haystack, f32); 3],
}

struct Index {
    entries: Vec<Entry>,
    settings: Arc<Settings>,
}

impl Index {
    fn new(ports: Vec<Port>, settings: Arc<Settings>) -> Self {
        let entries = ports
            .into_iter()
            .map(|port| Entry {
                key: format!("{ID}:{}:{}", port.pid, port.port),
                fields: [
                    (Haystack::new(&port.port.to_string()), 1.0),
                    (Haystack::new(&port.name), 1.0),
                    (
                        Haystack::new(&port.pid.to_string()),
                        settings.keyword_weight,
                    ),
                ],
                port,
            })
            .collect();
        Self { entries, settings }
    }

    fn find(&self, id: &str) -> Option<&Port> {
        self.entries
            .iter()
            .find(|e| e.key[ID.len() + 1..] == *id)
            .map(|e| &e.port)
    }
}

impl Snapshot for Index {
    fn search(&self, query: &Query, sink: &mut Sink<'_>) {
        for (local, entry) in (0u32..).zip(&self.entries) {
            if let Some(matched) = sink.score(query, &entry.fields) {
                sink.push(local, matched, Placement::Ranked);
            }
        }
    }

    fn browse(&self, sink: &mut Sink<'_>) {
        for local in 0..u32::try_from(self.entries.len()).unwrap_or(u32::MAX) {
            sink.list(local);
        }
    }

    fn key(&self, local: u32) -> &str {
        &self.entries[local as usize].key
    }

    fn resolve(&self, local: u32) -> Option<Item> {
        let port = &self.entries.get(local as usize)?.port;
        let settings = &self.settings;
        Some(Item {
            key: self.entries[local as usize].key.clone(),
            title: render(&settings.title_format, port),
            subtitle: Some(render(&settings.subtitle_format, port)),
            icon: port.app_bundle().map_or_else(
                || Icon::from_spec(&settings.icon),
                |bundle| Icon::File {
                    path: bundle.to_owned(),
                },
            ),
            kind: settings.kind.clone(),
            accessories: Vec::new(),
            primary_action: KILL_TITLE.to_owned(),
            arguments: Vec::new(),
        })
    }

    fn has_subtitle(&self, _: u32) -> bool {
        true
    }
}

/// Settings resolved from `[providers.ports]`.
#[derive(Debug, Clone)]
pub struct Settings {
    pub refresh_after: Duration,
    pub include_udp: bool,
    pub confirm: bool,
    pub title_format: String,
    pub subtitle_format: String,
    pub kind: String,
    pub icon: String,
    pub keyword_weight: f32,
}

impl Settings {
    pub fn from_config(config: &PortsConfig, keyword_weight: f32) -> Self {
        Self {
            refresh_after: Duration::from_millis(config.refresh_after_ms),
            include_udp: config.include_udp,
            confirm: config.confirm_kill,
            title_format: config.title_format.clone(),
            subtitle_format: config.subtitle_format.clone(),
            kind: config.kind.clone(),
            icon: config.icon.clone(),
            keyword_weight,
        }
    }
}

pub struct PortsProvider {
    info: ProviderInfo,
    settings: Arc<Settings>,
    index: Arc<ArcSwap<Index>>,
    refresher: Refresher,
    host: Arc<dyn Host>,
}

impl PortsProvider {
    pub fn new(config: &PortsConfig, settings: Settings, host: Arc<dyn Host>) -> Self {
        let settings = Arc::new(settings);
        let index = Arc::new(ArcSwap::from_pointee(Index::new(
            Vec::new(),
            Arc::clone(&settings),
        )));
        let refresher = Refresher::new(settings.refresh_after, {
            let settings = Arc::clone(&settings);
            let index = Arc::clone(&index);
            let host = Arc::clone(&host);
            // The first read fills a list nobody has seen yet.
            let read_before = AtomicBool::new(false);
            move || match listeners::get_all() {
                Ok(sockets) => {
                    let ports = group(sockets, settings.include_udp);
                    let changed = !index.load().entries.iter().map(|e| &e.port).eq(&ports);
                    index.store(Arc::new(Index::new(ports, Arc::clone(&settings))));
                    if read_before.swap(true, Ordering::Relaxed) && changed {
                        host.invalidated();
                    }
                }
                Err(e) => log::warn!("cannot list listening ports: {e}"),
            }
        });
        // Read once now, off the caller's thread, so the scope opens filled.
        refresher.expire();
        refresher.poke();
        Self {
            info: ProviderInfo {
                id: ID,
                weight: config.weight,
                section_title: config.section_title.clone(),
                ephemeral: true,
                hotkey_action: None,
                scope: Some(Scope {
                    title: config.title.clone(),
                    placeholder: config.placeholder.clone(),
                    icon: Icon::from_spec(&config.icon),
                    in_root: config.in_root,
                    layout: config.layout,
                    recents: 0,
                    keep_open: config.keep_open,
                }),
            },
            settings,
            index,
            refresher,
            host,
        }
    }

    fn signal(&self, id: &str, signal: Signal) -> Result<Outcome, ProviderError> {
        let index = self.index.load();
        let port = index
            .find(id)
            .ok_or_else(|| ProviderError::UnknownItem(format!("{ID}:{id}")))?;
        let pid = i32::try_from(port.pid)
            .map_err(|_| ProviderError::Failed(format!("invalid PID {}", port.pid)))?;
        kill(Pid::from_raw(pid), signal).map_err(|e| {
            ProviderError::Failed(format!(
                "Could not stop {} (PID {}): {e}",
                port.name, port.pid
            ))
        })?;
        let text = format!("Stopped {} on port {}", port.name, port.port);
        // The next query re-reads the sockets; tell the shell to ask.
        self.refresher.expire();
        self.host.invalidated();
        Ok(Outcome::stay(vec![Effect::Hud { text }]))
    }
}

impl Provider for PortsProvider {
    fn info(&self) -> &ProviderInfo {
        &self.info
    }

    fn snapshot(&self) -> Arc<dyn Snapshot> {
        self.refresher.poke();
        self.index.load_full()
    }

    fn actions(&self, id: &str) -> Option<Vec<Action>> {
        self.index.load().find(id)?;
        Some(vec![
            Action::new(KILL, KILL_TITLE, "xmark.octagon"),
            Action::new(
                FORCE_KILL,
                FORCE_KILL_TITLE,
                "bolt.trianglebadge.exclamationmark",
            ),
            Action::new(COPY_PID, COPY_PID_TITLE, "doc.on.doc"),
        ])
    }

    fn activate(&self, id: &str, action: &str, _: &[String]) -> Result<Outcome, ProviderError> {
        let confirm = |action_title: &str| {
            let index = self.index.load();
            let port = index.find(id)?;
            Some(Outcome::stay(vec![Effect::Confirm {
                key: format!("{ID}:{id}"),
                action_id: format!("{action}-confirmed"),
                item_title: render(&self.settings.title_format, port),
                action_title: action_title.to_owned(),
            }]))
        };
        match action {
            KILL if self.settings.confirm => {
                confirm(KILL_TITLE).ok_or_else(|| ProviderError::UnknownItem(id.to_owned()))
            }
            FORCE_KILL if self.settings.confirm => {
                confirm(FORCE_KILL_TITLE).ok_or_else(|| ProviderError::UnknownItem(id.to_owned()))
            }
            KILL | "kill-confirmed" => self.signal(id, Signal::SIGTERM),
            FORCE_KILL | "force-kill-confirmed" => self.signal(id, Signal::SIGKILL),
            COPY_PID => {
                let index = self.index.load();
                let port = index
                    .find(id)
                    .ok_or_else(|| ProviderError::UnknownItem(id.to_owned()))?;
                Ok(Outcome::dismiss(vec![Effect::copy_text(
                    port.pid.to_string(),
                )]))
            }
            other => Err(ProviderError::UnknownAction(other.to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn socket(
        pid: u32,
        name: &str,
        address: &str,
        protocol: Protocol,
        state: SocketState,
    ) -> Listener {
        Listener {
            process: listeners::Process {
                pid,
                name: name.into(),
                path: format!("/Applications/{name}.app/Contents/MacOS/{name}"),
            },
            socket: address.parse::<SocketAddr>().unwrap(),
            protocol,
            state,
        }
    }

    #[test]
    fn only_listening_tcp_sockets_by_default() {
        let ports = group(
            [
                socket(
                    1,
                    "node",
                    "127.0.0.1:3000",
                    Protocol::TCP,
                    SocketState::Listen,
                ),
                socket(
                    2,
                    "app",
                    "10.0.0.2:51000",
                    Protocol::TCP,
                    SocketState::Established,
                ),
                socket(3, "dns", "0.0.0.0:53", Protocol::UDP, SocketState::Closed),
            ],
            false,
        );
        assert_eq!(ports.iter().map(|p| p.port).collect::<Vec<_>>(), [3000]);
    }

    #[test]
    fn addresses_of_one_port_are_merged() {
        let ports = group(
            [
                socket(
                    1,
                    "node",
                    "127.0.0.1:3000",
                    Protocol::TCP,
                    SocketState::Listen,
                ),
                socket(1, "node", "[::1]:3000", Protocol::TCP, SocketState::Listen),
            ],
            false,
        );
        assert_eq!(
            (ports.len(), ports[0].addresses.clone()),
            (1, vec!["127.0.0.1".to_owned(), "::1".to_owned()])
        );
    }

    #[test]
    fn ports_are_sorted() {
        let ports = group(
            [
                socket(1, "b", "127.0.0.1:8080", Protocol::TCP, SocketState::Listen),
                socket(2, "a", "127.0.0.1:3000", Protocol::TCP, SocketState::Listen),
            ],
            false,
        );
        assert_eq!(
            ports.iter().map(|p| p.port).collect::<Vec<_>>(),
            [3000, 8080]
        );
    }

    #[test]
    fn udp_is_included_on_request() {
        let ports = group(
            [socket(
                3,
                "dns",
                "0.0.0.0:53",
                Protocol::UDP,
                SocketState::Closed,
            )],
            true,
        );
        assert_eq!(ports[0].protocol, "UDP");
    }

    #[test]
    fn app_bundle_is_found_from_the_executable() {
        let ports = group(
            [socket(
                1,
                "Figma",
                "127.0.0.1:44950",
                Protocol::TCP,
                SocketState::Listen,
            )],
            false,
        );
        assert_eq!(ports[0].app_bundle(), Some("/Applications/Figma.app"));
    }

    #[test]
    fn formats_fill_every_field() {
        let port = &group(
            [socket(
                7,
                "node",
                "127.0.0.1:3000",
                Protocol::TCP,
                SocketState::Listen,
            )],
            false,
        )[0];
        assert_eq!(
            render("{port} {name} {pid} {protocol} {address}", port),
            "3000 node 7 TCP 127.0.0.1"
        );
    }
}
