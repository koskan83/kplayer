//! The account at plex.tv: signing in with a short code, and finding the servers it may use.

use crate::parse::{flag, list, number, text};
use crate::{Client, agent, check, headers, read};
use kplayer_jellyfin::{Device, Error, Result, Session};
use serde_json::Value;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

pub const PLEX_TV: &str = "https://plex.tv";
const ANSWER_WITHIN: Duration = Duration::from_secs(6);
/// Once one address of a server has answered, how long a better one may still take.
const BETTER_WITHIN: Duration = Duration::from_millis(800);

/// What the user types at plex.tv/link.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    id: String,
    pub code: String,
}

/// The servers of an account.
#[derive(Clone, Default)]
pub struct Found {
    pub clients: Vec<Client>,
    /// Names of the user's own that did not answer.
    pub silent: Vec<String>,
}

#[derive(Clone)]
pub struct Account {
    agent: ureq::Agent,
    device: Device,
    url: String,
}

/// An address of a server; lower ranks are preferred.
#[derive(Debug, Clone, PartialEq)]
struct Address {
    rank: u8,
    url: String,
}

fn addresses(resource: &Value) -> Vec<Address> {
    let mut all = Vec::new();
    for c in list(resource, "connections") {
        let Some(uri) = text(c, "uri") else { continue };
        let local = flag(c, "local");
        let rank = if flag(c, "relay") { 3 } else if local { 0 } else { 2 };
        all.push(Address { rank, url: uri.trim_end_matches('/').to_string() });
        // Some routers refuse names that lead into the home network. The number still works there.
        if local && !flag(resource, "httpsRequired") && uri.starts_with("https://") {
            if let (Some(host), Some(port)) = (text(c, "address").filter(|a| !a.contains(':')), number(c, "port")) {
                all.push(Address { rank: 1, url: format!("http://{host}:{port}") });
            }
        }
    }
    all.sort_by_key(|a| a.rank);
    all.dedup();
    all
}

impl Account {
    pub fn new(url: &str, device: Device) -> Self {
        Self { agent: agent(), device, url: url.trim_end_matches('/').into() }
    }

    fn get(&self, path: &str, token: Option<&str>) -> Result<Value> {
        let request = self.agent.get(format!("{}{path}", self.url));
        read(headers(&self.device, token).into_iter().fold(request, |r, (k, v)| r.header(k, v)).call()?)
    }

    pub fn pin_start(&self) -> Result<Pin> {
        let request = self.agent.post(format!("{}/api/v2/pins", self.url));
        let request = headers(&self.device, None).into_iter().fold(request, |r, (k, v)| r.header(k, v));
        let answer = read(request.send_empty()?)?;
        match (text(&answer, "id"), text(&answer, "code")) {
            (Some(id), Some(code)) => Ok(Pin { id, code }),
            _ => Err(Error::Network("το plex.tv δεν έδωσε κωδικό".into())),
        }
    }

    /// `None` until the code has been typed at plex.tv/link.
    pub fn pin_poll(&self, pin: &Pin) -> Result<Option<Session>> {
        let answer = self.get(&format!("/api/v2/pins/{}", pin.id), None)?;
        let Some(token) = text(&answer, "authToken") else { return Ok(None) };
        let user = self.get("/api/v2/user", Some(&token))?;
        let name = ["friendlyName", "title", "username"].iter().find_map(|f| text(&user, f));
        let id = text(&user, "id").ok_or(Error::Network("το plex.tv δεν έδωσε λογαριασμό".into()))?;
        Ok(Some(Session { user_id: id, user_name: name.unwrap_or_default(), token }))
    }

    /// Looks for every server of the account at once.
    pub fn servers(&self, session: &Session) -> Result<Found> {
        let answer = self.get("/api/v2/resources?includeHttps=1&includeRelay=1", Some(&session.token))?;
        let mut servers: Vec<_> = answer.as_array().into_iter().flatten().collect();
        servers.retain(|r| text(r, "provides").is_some_and(|p| p.split(',').any(|p| p == "server")));
        servers.sort_by_key(|r| !flag(r, "owned"));
        let reached: Vec<_> = std::thread::scope(|s| {
            let all: Vec<_> = servers.iter().map(|r| s.spawn(|| self.reach(r))).collect();
            all.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mut found = Found::default();
        for (server, client) in servers.iter().zip(reached) {
            match client {
                Some(client) => found.clients.push(client),
                None if flag(server, "owned") => found.silent.extend(text(server, "name")),
                None => {}
            }
        }
        Ok(found)
    }

    /// Tries all addresses of a server together and keeps the best that answers.
    fn reach(&self, resource: &Value) -> Option<Client> {
        let machine = text(resource, "clientIdentifier")?;
        let token = text(resource, "accessToken")?;
        let addresses = addresses(resource);
        let (tx, answers) = channel();
        for (i, address) in addresses.iter().enumerate() {
            let (tx, agent, url, machine) = (tx.clone(), self.agent.clone(), address.url.clone(), machine.clone());
            std::thread::spawn(move || {
                // The token is not sent before the server has said who it is.
                let request = agent.get(format!("{url}/identity")).header("Accept", "application/json");
                let answer = request.config().timeout_global(Some(ANSWER_WITHIN)).build().call();
                let known = answer.map_err(Error::from).and_then(read);
                let same = known.is_ok_and(|a| text(&a["MediaContainer"], "machineIdentifier").as_deref() == Some(&machine));
                let _ = tx.send((i, same));
            });
        }
        drop(tx);
        let mut open = vec![true; addresses.len()];
        let mut best: Option<usize> = None;
        let mut until = Instant::now() + ANSWER_WITHIN;
        // Until nothing better than what has been found can still answer.
        while (0..best.unwrap_or(addresses.len())).any(|i| open[i]) {
            match answers.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok((i, works)) => {
                    open[i] = false;
                    if works && best.is_none_or(|b| i < b) {
                        if best.is_none() {
                            until = until.min(Instant::now() + BETTER_WITHIN);
                        }
                        best = Some(i);
                    }
                }
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break,
            }
        }
        Some(Client {
            agent: self.agent.clone(),
            device: self.device.clone(),
            url: addresses[best?].url.clone(),
            token,
            machine,
            name: text(resource, "name").unwrap_or_default(),
        })
    }

    /// Revokes the token of this installation.
    pub fn sign_out(&self, session: &Session) -> Result<()> {
        let request = self.agent.delete(format!("{}/api/v2/users/signout", self.url));
        let request = headers(&self.device, Some(&session.token)).into_iter().fold(request, |r, (k, v)| r.header(k, v));
        check(&request.call()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn prefers_the_home_network() {
        let mut server = json!({ "httpsRequired": false, "connections": [
            { "uri": "https://relay:8443", "relay": true, "local": false },
            { "uri": "https://1-2-3-4.x.plex.direct:32400", "address": "1.2.3.4", "port": 32400, "local": false, "relay": false },
            { "uri": "https://10-0-0-5.x.plex.direct:32400", "address": "10.0.0.5", "port": 32400, "local": true, "relay": false },
        ]});
        let urls = |s: &Value| addresses(s).into_iter().map(|a| a.url).collect::<Vec<_>>();
        let [home, away] = ["https://10-0-0-5.x.plex.direct:32400", "https://1-2-3-4.x.plex.direct:32400"];
        assert_eq!(urls(&server), [home, "http://10.0.0.5:32400", away, "https://relay:8443"]);
        server["httpsRequired"] = json!(true);
        assert_eq!(urls(&server), [home, away, "https://relay:8443"]);
    }
}
