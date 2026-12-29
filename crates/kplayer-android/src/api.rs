use crate::extras;
use crate::pages::{self, Layout, Page, Place, Play, Top};
use crate::sources::{Client, Sources};
use crate::translation::{Source, Translation};
use kplayer_fetch::release::{self, ANDROID, RELEASES, Release};
use kplayer_jellyfin::{Device, Error, Item, Report, Server, Session, Stream};
use kplayer_plex::{Account, PLEX_TV, Pin};
use kplayer_subs::{Found, Sites};
use kplayer_tv::BuiltIn;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};
use std::time::Duration;

/// What the user reads, and whether Jellyfin wants a new sign-in.
struct Problem {
    text: String,
    signed_out: bool,
}

impl From<Error> for Problem {
    fn from(e: Error) -> Self {
        Self { text: e.to_string(), signed_out: false }
    }
}

impl From<&str> for Problem {
    fn from(text: &str) -> Self {
        Self { text: text.into(), signed_out: false }
    }
}

impl From<pages::Failure> for Problem {
    fn from(f: pages::Failure) -> Self {
        Self { signed_out: f.jellyfin && f.error == Error::Unauthorized, text: f.error.to_string() }
    }
}

fn plain(text: String) -> Problem {
    Problem { text, signed_out: false }
}

type Answer = Result<Value, Problem>;

/// What is being watched from a server.
#[derive(Clone)]
struct Now {
    client: Client,
    stream: Stream,
}

pub struct App {
    device: Device,
    data: PathBuf,
    plex_url: Mutex<String>,
    sources: RwLock<Sources>,
    /// Everything shown so far. Kotlin knows things only by their id.
    items: Mutex<HashMap<String, Item>>,
    /// A Jellyfin that has answered, until someone signs in.
    server: Mutex<Option<Server>>,
    secret: Mutex<String>,
    pin: Mutex<Option<Pin>>,
    plex_session: Mutex<Option<Session>>,
    now: Mutex<Option<Now>>,
    translation: Mutex<Option<Translation>>,
    subtitle_sites: Mutex<Sites>,
    /// Of the last search.
    subtitles: Mutex<Vec<Found>>,
    tv_lists: Mutex<Vec<BuiltIn>>,
    releases_url: Mutex<String>,
    /// The newer version of the app that was found.
    update: Mutex<Option<Release>>,
    /// Bytes of it that are here.
    update_done: AtomicU64,
}

fn text<'a>(v: &'a Value, field: &str) -> &'a str {
    v[field].as_str().unwrap_or("")
}

fn session(v: &Value) -> Option<Session> {
    let get = |f: &str| Some(text(v, f)).filter(|t| !t.is_empty()).map(String::from);
    Some(Session { user_id: get("user_id")?, user_name: text(v, "user_name").into(), token: get("token")? })
}

fn session_json(url: &str, s: &Session) -> Value {
    json!({ "url": url, "user_id": s.user_id, "user_name": s.user_name, "token": s.token })
}

/// One line below a title.
fn about(item: &Item) -> String {
    if let Some(left) = pages::remaining(item) {
        return left;
    }
    match item.kind.as_str() {
        "Episode" => item.episode_code().unwrap_or_default(),
        _ => item.production_year.map(|y| y.to_string()).unwrap_or_default(),
    }
}

fn full_title(item: &Item) -> String {
    match (&item.series_name, item.episode_code()) {
        (Some(series), Some(code)) => format!("{series} {code} · {}", item.title()),
        _ => item.title().to_string(),
    }
}

fn item_json(item: &Item) -> Value {
    json!({
        "id": item.id, "title": item.title(), "series": item.series_name, "full": full_title(item),
        "about": about(item), "kind": item.kind, "playable": item.is_playable(),
        "progress": item.progress(), "position": item.resume_position(), "duration": item.duration(),
        "played": item.played(), "overview": item.overview, "year": item.production_year,
        "image": item.image().is_some(), "backdrop": item.backdrop().is_some(),
    })
}

fn play_json(play: &Play) -> Value {
    json!({ "item": item_json(&play.item), "text": play.text })
}

fn page_json(page: &Page) -> Value {
    let top = page.top.as_ref().map(|top| match top {
        Top::Title(item, play) => json!({ "item": item_json(item), "play": play.as_ref().map(play_json) }),
        Top::Hero { item, play, why, more } => {
            json!({ "item": item_json(item), "play": play_json(play), "why": why, "more": more.as_ref().map(|m| &m.id) })
        }
    });
    let section = |s: &pages::Section| {
        let items: Vec<_> = s.items.iter().map(item_json).collect();
        json!({ "title": s.title, "wide": s.layout.is_wide(), "grid": s.layout == Layout::Grid, "items": items })
    };
    let views = page.views.as_ref().map(|v| v.iter().map(item_json).collect::<Vec<_>>());
    json!({ "top": top, "sections": page.sections.iter().map(section).collect::<Vec<_>>(), "views": views, "problem": page.problem })
}

impl App {
    /// `data` is where translations, subtitles and lists of channels are kept.
    pub fn new(device_id: &str, device_name: &str, data: PathBuf) -> Self {
        Self {
            device: Device { id: device_id.into(), name: device_name.into() },
            data,
            plex_url: Mutex::new(PLEX_TV.into()),
            sources: RwLock::default(),
            items: Mutex::default(),
            server: Mutex::default(),
            secret: Mutex::default(),
            pin: Mutex::default(),
            plex_session: Mutex::default(),
            now: Mutex::default(),
            translation: Mutex::default(),
            subtitle_sites: Mutex::default(),
            subtitles: Mutex::default(),
            tv_lists: Mutex::new(kplayer_tv::built_in()),
            releases_url: Mutex::new(RELEASES.into()),
            update: Mutex::default(),
            update_done: AtomicU64::default(),
        }
    }

    /// For tests: a stand-in for plex.tv.
    pub fn use_plex(&self, url: &str) {
        *self.plex_url.lock().unwrap() = url.into();
    }

    /// For tests: a stand-in for GitHub.
    pub fn use_releases(&self, url: &str) {
        *self.releases_url.lock().unwrap() = url.into();
    }

    /// For tests: stand-ins for the sites with subtitles.
    pub fn use_subtitle_sites(&self, sites: Sites) {
        *self.subtitle_sites.lock().unwrap() = sites;
    }

    /// For tests: other lists than the public ones.
    pub fn use_tv_lists(&self, lists: Vec<BuiltIn>) {
        *self.tv_lists.lock().unwrap() = lists;
    }

    pub fn call(&self, request: &str) -> String {
        let request: Value = serde_json::from_str(request).unwrap_or_default();
        let answer = match self.answer(&request) {
            Ok(value) => json!({ "ok": value }),
            Err(p) => json!({ "error": p.text, "signed_out": p.signed_out }),
        };
        answer.to_string()
    }

    fn answer(&self, r: &Value) -> Answer {
        match text(r, "op") {
            "restore" => Ok(self.restore(r)),
            "jellyfin_connect" => self.jellyfin_connect(text(r, "address")),
            "jellyfin_login" => {
                let session = self.server()?.sign_in(text(r, "user"), text(r, "password")).map_err(|e| match e {
                    Error::Unauthorized => Problem::from("Λάθος όνομα ή κωδικός."),
                    e => e.into(),
                })?;
                self.jellyfin_signed_in(session)
            }
            "jellyfin_quick_start" => {
                let quick = self.server()?.quick_connect_start()?;
                *self.secret.lock().unwrap() = quick.secret;
                Ok(json!(quick.code))
            }
            "jellyfin_quick_poll" => {
                let secret = self.secret.lock().unwrap().clone();
                match self.server()?.quick_connect_poll(&secret)? {
                    Some(session) => self.jellyfin_signed_in(session),
                    None => Ok(Value::Null),
                }
            }
            "jellyfin_sign_out" => {
                let client = self.sources.write().unwrap().jellyfin.take();
                // Forgotten here also when the server cannot be told.
                Ok(json!(client.is_none_or(|c| c.sign_out().is_ok())))
            }
            "plex_pin" => {
                let pin = self.account().pin_start()?;
                let code = pin.code.clone();
                *self.pin.lock().unwrap() = Some(pin);
                Ok(json!(code))
            }
            "plex_poll" => {
                let pin = self.pin.lock().unwrap().clone().ok_or("Ζήτησε νέο κωδικό.")?;
                let Some(session) = self.account().pin_poll(&pin)? else { return Ok(Value::Null) };
                let answer = session_json("", &session);
                *self.plex_session.lock().unwrap() = Some(session.clone());
                // Signed in even when no server answers now.
                let problem = self.find_plex(&session);
                Ok(json!({ "session": answer, "problem": problem }))
            }
            "plex_sign_out" => {
                self.sources.write().unwrap().plex.clear();
                let session = self.plex_session.lock().unwrap().take();
                Ok(json!(session.is_none_or(|s| self.account().sign_out(&s).is_ok())))
            }
            "page" => self.page(r),
            "stream" => self.stream(text(r, "id")),
            "next" => self.next(text(r, "id")),
            "report" => self.report(r),
            "translate" => self.translate(r),
            "translate_poll" => {
                let position = r["position"].as_f64().unwrap_or(0.0);
                let translation = self.translation.lock().unwrap();
                Ok(translation.as_ref().map_or(Value::Null, |t| t.poll(position, r["shown"] != false)))
            }
            "translate_stop" => {
                self.translation.lock().unwrap().take();
                Ok(Value::Null)
            }
            "subs_search" => Ok(self.subs_search(r)),
            "subs_download" => self.subs_download(r),
            "tv_channels" => {
                let own: Vec<String> = r["lists"].as_array().into_iter().flatten().filter_map(|l| Some(l.as_str()?.into())).collect();
                let public = self.tv_lists.lock().unwrap().clone();
                let answer = kplayer_tv::channels_from(&public, &own, &self.data.join("tv"), r["refresh"] == true);
                Ok(extras::channels_json(&answer))
            }
            "update_look" => {
                let agent = kplayer_fetch::agent(Some(Duration::from_secs(30)));
                let address = self.releases_url.lock().unwrap().clone();
                let found = release::newer(&agent, &address, ANDROID, text(r, "version")).map_err(plain)?;
                if found.is_none() {
                    release::tidy(&self.data.join("updates"), None);
                }
                let answer = found.as_ref().map_or(Value::Null, |f| json!({ "version": f.version, "size": f.size }));
                *self.update.lock().unwrap() = found;
                Ok(answer)
            }
            "update_fetch" => {
                let found = self.update.lock().unwrap().clone().ok_or("Κάνε ξανά έλεγχο για νέα έκδοση.")?;
                self.update_done.store(0, Ordering::Relaxed);
                let note = |bytes| self.update_done.store(bytes, Ordering::Relaxed);
                let file = found.fetch(&kplayer_fetch::agent(None), &self.data.join("updates"), &AtomicBool::new(false), note);
                Ok(json!(file.map_err(plain)?))
            }
            "update_progress" => {
                let size = self.update.lock().unwrap().as_ref().map_or(1, |u| u.size);
                Ok(json!(self.update_done.load(Ordering::Relaxed) as f64 / size as f64))
            }
            op => Err(Problem { text: format!("unknown request: {op}"), signed_out: false }),
        }
    }

    fn account(&self) -> Account {
        Account::new(&self.plex_url.lock().unwrap(), self.device.clone())
    }

    fn server(&self) -> Result<Server, Problem> {
        self.server.lock().unwrap().clone().ok_or("Σύνδεσε πρώτα τον server.".into())
    }

    /// Goes back to where the user was signed in. Says what did not work.
    fn restore(&self, r: &Value) -> Value {
        let mut problems = Vec::new();
        std::thread::scope(|s| {
            let jellyfin = s.spawn(|| {
                let session = session(&r["jellyfin"])?;
                match Server::connect(text(&r["jellyfin"], "url"), self.device.clone()) {
                    Ok(server) => {
                        self.sources.write().unwrap().jellyfin = Some(server.with_session(session));
                        None
                    }
                    Err(e) => Some(format!("Jellyfin: {e}")),
                }
            });
            let plex = s.spawn(|| {
                let session = session(&r["plex"])?;
                *self.plex_session.lock().unwrap() = Some(session.clone());
                self.find_plex(&session)
            });
            problems.extend(jellyfin.join().unwrap());
            problems.extend(plex.join().unwrap());
        });
        json!({ "problems": problems, "empty": self.sources.read().unwrap().is_empty() })
    }

    fn find_plex(&self, session: &Session) -> Option<String> {
        match self.account().servers(session) {
            Ok(found) => {
                let none = found.clients.is_empty() && found.silent.is_empty();
                self.sources.write().unwrap().plex = found.clients;
                if none {
                    return Some("Plex: ο λογαριασμός δεν έχει servers.".into());
                }
                (!found.silent.is_empty()).then(|| format!("Plex: δεν απαντάει: {}", found.silent.join(", ")))
            }
            Err(e) => Some(format!("Plex: {e}")),
        }
    }

    fn jellyfin_connect(&self, address: &str) -> Answer {
        let server = Server::connect(address, self.device.clone())?;
        let quick = server.quick_connect_enabled().unwrap_or(false);
        let answer = json!({ "url": server.url, "name": server.name, "quick": quick });
        *self.server.lock().unwrap() = Some(server);
        Ok(answer)
    }

    fn jellyfin_signed_in(&self, session: Session) -> Answer {
        let server = self.server()?;
        let answer = session_json(&server.url, &session);
        self.sources.write().unwrap().jellyfin = Some(server.with_session(session));
        Ok(answer)
    }

    fn remember(&self, page: &Page) {
        let mut items = self.items.lock().unwrap();
        let mut keep = |item: &Item| drop(items.insert(item.id.clone(), item.clone()));
        page.sections.iter().flat_map(|s| &s.items).chain(page.views.iter().flatten()).for_each(&mut keep);
        match &page.top {
            Some(Top::Title(item, play)) => {
                keep(item);
                play.iter().for_each(|p| keep(&p.item));
            }
            Some(Top::Hero { item, more, .. }) => {
                // Only the name is known of the series; what is known already says more.
                if let Some(more) = more.as_ref().filter(|m| m.kind == "Series") {
                    items.entry(more.id.clone()).or_insert_with(|| more.clone());
                }
                items.insert(item.id.clone(), item.clone());
            }
            None => {}
        }
    }

    fn item(&self, id: &str) -> Result<Item, Problem> {
        if let Some(item) = self.items.lock().unwrap().get(id) {
            return Ok(item.clone());
        }
        // Android may have ended the app in the meantime.
        Ok(self.client(id)?.item(id)?)
    }

    fn client(&self, id: &str) -> Result<Client, Problem> {
        self.sources.read().unwrap().of(id).ok_or("Ο server δεν είναι συνδεδεμένος.".into())
    }

    fn page(&self, r: &Value) -> Answer {
        let place = match text(r, "place") {
            "home" => Place::Home,
            "search" => Place::Search(text(r, "term").into()),
            _ => {
                let item = self.item(text(r, "id"))?;
                if item.is_playable() || item.kind == "Series" { Place::Title(item) } else { Place::Folder(item) }
            }
        };
        let mut sources = self.sources.read().unwrap().clone();
        sources.hidden = r["hidden"].as_array().into_iter().flatten().filter_map(|id| Some(id.as_str()?.to_string())).collect();
        let page = pages::fetch(&sources, &place)?;
        self.remember(&page);
        Ok(page_json(&page))
    }

    pub fn image(&self, id: &str, backdrop: bool, width: u32) -> Option<Vec<u8>> {
        let item = self.items.lock().unwrap().get(id).cloned()?;
        let image = if backdrop { item.backdrop() } else { item.image() }?;
        self.client(id).ok()?.image(&image, width).ok()
    }

    fn stream(&self, id: &str) -> Answer {
        let client = self.client(id)?;
        // Fresh, for the place where it was left.
        let item = client.item(id)?;
        let stream = client.stream(id)?;
        let preferred = stream.preferred_subtitle();
        let subtitles: Vec<_> = stream
            .subtitles
            .iter()
            .enumerate()
            .map(|(i, s)| json!({ "url": s.url, "title": s.title, "language": s.language, "select": Some(i) == preferred }))
            .collect();
        let answer = json!({
            "url": stream.url, "headers": client.media_header(), "title": full_title(&item),
            "position": item.resume_position(), "subtitles": subtitles,
        });
        self.items.lock().unwrap().insert(item.id.clone(), item);
        *self.now.lock().unwrap() = Some(Now { client, stream });
        Ok(answer)
    }

    fn next(&self, id: &str) -> Answer {
        let next = self.client(id)?.next_episode(&self.item(id)?)?;
        Ok(next.map_or(Value::Null, |item| {
            let answer = item_json(&item);
            self.items.lock().unwrap().insert(item.id.clone(), item);
            answer
        }))
    }

    fn report(&self, r: &Value) -> Answer {
        let Some(now) = self.now.lock().unwrap().clone() else { return Ok(Value::Null) };
        // A late report must not be about the next video.
        if now.stream.item_id != text(r, "id") {
            return Ok(Value::Null);
        }
        let what = match text(r, "what") {
            "started" => Report::Started,
            "stopped" => Report::Stopped,
            _ => Report::Progress,
        };
        now.client.report(&now.stream, what, r["position"].as_f64().unwrap_or(0.0), r["paused"] == true)?;
        Ok(Value::Null)
    }

    /// `name`: of the file, or what the user typed. `id`: the video, when it is on a server.
    fn subs_search(&self, r: &Value) -> Value {
        // Without the server there is still the name.
        let known = Some(text(r, "id")).filter(|id| !id.is_empty() && r["typed"] != true);
        let item = known.and_then(|id| self.item(id).ok());
        let query = extras::query(text(r, "name"), item.as_ref());
        let sites = self.subtitle_sites.lock().unwrap().clone();
        let answer = kplayer_subs::search_at(&sites, &query, &extras::keys(r));
        let json = extras::found_json(&query.label(), &answer);
        *self.subtitles.lock().unwrap() = answer.found;
        json
    }

    fn subs_download(&self, r: &Value) -> Answer {
        let is_it = |f: &&Found| f.id == text(r, "id") && f.provider == text(r, "provider");
        let found = self.subtitles.lock().unwrap().iter().find(is_it).cloned();
        let found = found.ok_or("Ψάξε ξανά για υπότιτλους.")?;
        let sites = self.subtitle_sites.lock().unwrap().clone();
        let file = kplayer_subs::download_at(&sites, &found, &extras::keys(r), &self.data.join("subtitles"));
        let file = file.map_err(|text| Problem { text, signed_out: false })?;
        Ok(json!({ "file": file, "language": found.language, "name": found.name }))
    }

    /// `file`: the subtitle file, if the track is one. `nth`: which of the tracks inside the video.
    /// `path`: the video, when it is on this device. `id`: the video, when it is on a server.
    fn translate(&self, r: &Value) -> Answer {
        let (file, path, nth) = (text(r, "file"), text(r, "path"), r["nth"].as_u64().unwrap_or(0) as usize);
        // Taken first, so that it is closed whatever happens.
        #[cfg(unix)]
        let open = r["fd"].as_i64().and_then(|n| i32::try_from(n).ok()).filter(|n| *n > 2).map(|n| {
            use std::os::fd::FromRawFd;
            // SAFETY: Kotlin has let go of it for us.
            unsafe { std::fs::File::from_raw_fd(n) }
        });
        let now = self.now.lock().unwrap().clone().filter(|n| n.stream.item_id == text(r, "id"));
        let source = match now {
            Some(Now { client, stream }) => {
                let known = match file {
                    "" => stream.embedded.get(nth),
                    file => stream.subtitles.iter().map(|s| &s.url).find(|url| *url == file),
                };
                match known {
                    Some(url) => Source::Server(client, url.clone()),
                    None if !file.is_empty() => Source::File(file.into()),
                    None if !client.is_jellyfin() && stream.url.to_ascii_lowercase().ends_with(".mkv") => {
                        Source::RemoteMkv(client, stream.url, nth)
                    }
                    None => return Err(ONLY_MKV.into()),
                }
            }
            None if !file.is_empty() => Source::File(file.into()),
            #[cfg(unix)]
            None if let Some(open) = open && path.to_ascii_lowercase().ends_with(".mkv") => Source::Open(open, nth),
            None if path.to_ascii_lowercase().ends_with(".mkv") => Source::Mkv(path.into(), nth),
            None => return Err(ONLY_MKV.into()),
        };
        let position = r["position"].as_f64().unwrap_or(0.0);
        let cache = self.data.join("translations");
        let started = Translation::start(source, position, r["address"].as_str(), text(r, "model"), text(r, "key"), cache);
        *self.translation.lock().unwrap() = Some(started);
        Ok(Value::Null)
    }
}

const ONLY_MKV: &str = "Υπότιτλοι μέσα στο βίντεο μεταφράζονται μόνο από αρχεία mkv ή από το Jellyfin.";
