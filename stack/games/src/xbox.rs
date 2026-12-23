// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! Xbox over its web API, for the player whose Microsoft account signed in.
//! See issue #1437.
//!
//! Microsoft's pages describe the sign-in of a website, the change of an
//! achievement, the list of them, and the boards. They describe no web call
//! that sets a score, so there is none here.
//!
//! - **One sign-in, three tokens.** The access token of the Microsoft account
//!   is changed into a user token, and that into one for Xbox. The last one
//!   is used until Xbox says that it has ended.
//! - **A sign-in that fails is never a no to a score or an achievement**: the
//!   outbox drops what is refused.

use crate::google::{escaped, is_word, read, text};
use crate::{Achievement, Among, Error, Games, Places, Player, Progress, Score, Span, MAX_SCORES};
use client::bearer::in_the_open;
use client::request::Request;
use client::{Options, Response};
use json::Value;
use std::sync::{Mutex, MutexGuard};

/// What to ask for at the sign-in to the Microsoft account.
pub const SCOPE: &str = "xboxlive.signin";
/// The sandbox of all players and all games that are out.
pub const RETAIL: &str = "RETAIL";

/// The most pages of achievements that are read: more are an error, not left out.
const MAX_PAGES: usize = 20;
/// Up to here a JSON number is exact.
const EXACT: f64 = 9_007_199_254_740_992.0;

type Source = Box<dyn Fn() -> Result<Option<String>, String> + Send + Sync>;

/// The game, as Partner Center has it.
#[derive(Clone, Copy, Debug)]
pub struct Title<'a> {
    /// The service configuration id (SCID), a GUID.
    pub scid: &'a str,
    /// The title id, in decimal.
    pub id: u32,
    /// `RETAIL`, or the sandbox of a game that is not out yet.
    pub sandbox: &'a str,
    /// The achievements that take several steps, each with how many it takes in
    /// all: Xbox only knows percent.
    pub steps: &'a [(&'a str, u32)],
    /// The boards where a low score is the better one, such as a time.
    pub lowest_first: &'a [&'a str],
}

/// The token for Xbox and whose it is.
#[derive(Clone)]
struct Session {
    player: Player,
    header: String,
}

/// The achievements of one player on Xbox, and the boards.
pub struct Xbox {
    /// The address of a stand-in; `None` is Xbox itself.
    stand_in: Option<String>,
    source: Source,
    session: Mutex<Option<Session>>,
    scid: String,
    title: u32,
    sandbox: String,
    steps: Vec<(String, u32)>,
    lowest_first: Vec<String>,
    options: Options,
}

/// Not a clear yes, and not a clear no either.
fn no_sense() -> Error {
    Error::Unavailable("an answer that Microsoft does not document".into())
}

/// An id of a board or an achievement goes into the address: only a plain word does.
fn checked(id: &str) -> Result<&str, Error> {
    if is_word(id) { Ok(id) } else { Err(Error::Refused("an id that is not one of Xbox".into())) }
}

fn is_guid(id: &str) -> bool {
    id.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && id.bytes().all(|b| b == b'-' || b.is_ascii_hexdigit())
}

fn object(entries: Vec<(&str, Value)>) -> Value {
    Value::Object(entries.into_iter().map(|(key, value)| (key.to_string(), value)).collect())
}

fn string(text: &str) -> Value {
    Value::String(text.to_string())
}

/// A whole number, which Microsoft's pages write as a number in one place and as text in another.
fn whole(value: &Value) -> Option<i64> {
    match value {
        Value::Number(number) if number.fract() == 0.0 && number.abs() < EXACT => Some(*number as i64),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

/// The token in an answer of the sign-in, fit for a header.
fn token(value: &Value) -> Option<&str> {
    text(value, "Token").filter(|token| !token.is_empty() && token.bytes().all(|b| b.is_ascii_graphic()))
}

/// Of the one person whose token was sent.
fn claims(value: &Value) -> Option<&Value> {
    match value.get("DisplayClaims")?.get("xui")? {
        Value::Array(people) if people.len() == 1 => people.first(),
        _ => None,
    }
}

fn read_session(value: &Value) -> Option<Session> {
    let (token, claims) = (token(value)?, claims(value)?);
    let id = text(claims, "xid").filter(|id| is_word(id) && id.bytes().all(|b| b.is_ascii_digit()))?;
    let hash = text(claims, "uhs").filter(|hash| is_word(hash))?;
    let player = Player { id: id.to_string(), name: text(claims, "gtg").unwrap_or("").to_string() };
    Some(Session { player, header: format!("XBL3.0 x={hash};{token}") })
}

/// Why the sign-in failed. Never `Refused`: the outbox would drop what waits.
fn no_entry(response: &Response) -> Error {
    let code = read(&response.body).and_then(|value| whole(value.get("XErr")?)).and_then(|code| u32::try_from(code).ok()).unwrap_or(0);
    match (code, response.status) {
        // A user token that has ended, or is none.
        (0x8015_DC22 | 0x8015_DC26, _) => Error::NotSignedIn,
        // An outage at Xbox.
        (0x8015_DC31 | 0x8015_DC32, _) => Error::Unavailable(format!("Xbox can sign in nobody now ({code:#X})")),
        (0x8015_DC12, _) => Error::NotAllowed(format!("this account or this app may not use the sandbox ({code:#X})")),
        (0x8015_DC03 | 0x8015_DC05 | 0x8015_DC09..=0x8015_DC10 | 0x8015_DC13, _) => {
            Error::NotAllowed(format!("the player has to settle something with the account at https://xbox.com first ({code:#X})"))
        }
        (0, 401) => Error::NotSignedIn,
        (0, status @ (400 | 403)) => Error::NotAllowed(format!("the sign-in to Xbox: status {status}")),
        (0, status) => Error::Unavailable(format!("the sign-in to Xbox: status {status}")),
        (code, _) => Error::NotAllowed(format!("the sign-in to Xbox: {code:#X}")),
    }
}

/// What an answer of Xbox that is not a yes says.
fn refused(status: u16) -> Error {
    let why = format!("status {status}");
    match status {
        401 => Error::NotSignedIn,
        403 => Error::NotAllowed(why),
        400 | 404 | 410 => Error::Refused(why),
        _ => Error::Unavailable(why),
    }
}

fn percent_of(steps: u32, total: u32) -> u32 {
    let total = u64::from(total.max(1));
    (u64::from(steps).min(total) * 100 / total) as u32
}

/// The fewest steps that make this percentage.
fn steps_of(percent: u32, total: u32) -> u32 {
    (u64::from(percent) * u64::from(total)).div_ceil(100) as u32
}

/// How far a player has come, in percent. Only a requirement of 100 is one of percent.
fn percent(progression: &Value) -> Option<u32> {
    let requirement = match progression.get("requirements") {
        None | Some(Value::Null) => return Some(0),
        Some(Value::Array(all)) => match all.as_slice() {
            [one] => one,
            _ => return Some(0),
        },
        Some(_) => return None,
    };
    match (requirement.get("current"), whole(requirement.get("target")?)) {
        (None | Some(Value::Null), _) => Some(0),
        (Some(current), Some(100)) => u32::try_from(whole(current)?).ok().map(|percent| percent.min(100)),
        _ => Some(0),
    }
}

fn read_score(value: &Value) -> Option<Score> {
    // One of Microsoft's examples has a list of values, the other one value.
    let shown = match value.get("values") {
        Some(Value::Array(values)) => values.first()?,
        Some(_) => return None,
        None => value.get("value")?,
    };
    let score = whole(shown)?;
    let id = u64::try_from(whole(value.get("xuid")?)?).ok()?.to_string();
    let rank = u64::try_from(whole(value.get("rank")?)?).ok().filter(|rank| *rank > 0)?;
    let written = |value: &Value| value.as_str().map(str::to_string);
    let player = Player { id, name: value.get("gamertag").and_then(written).unwrap_or_default() };
    Some(Score { player, rank: Some(rank), score, text: written(shown).unwrap_or_else(|| score.to_string()) })
}

impl Xbox {
    /// `source` gives an access token of the player's Microsoft account that is
    /// good now, with the scope `SCOPE`. It is called for the first request, and
    /// again when Xbox says that its own token has ended. `Ok(None)` means that
    /// nobody is signed in any more; `Err` that it can't be known now.
    /// `options.tls` has to hold the roots that Microsoft's certificates lead to.
    pub fn new(title: &Title, source: impl Fn() -> Result<Option<String>, String> + Send + Sync + 'static, options: Options) -> Result<Xbox, Error> {
        if !is_guid(title.scid) {
            return Err(Error::Refused("a SCID that is no GUID".into()));
        }
        Ok(Xbox {
            stand_in: None,
            source: Box::new(source),
            session: Mutex::new(None),
            scid: title.scid.to_string(),
            title: title.id,
            sandbox: title.sandbox.to_string(),
            steps: title.steps.iter().map(|(id, total)| (id.to_string(), *total)).collect(),
            lowest_first: title.lowest_first.iter().map(|board| board.to_string()).collect(),
            options,
        })
    }

    /// The same with a stand-in for all of Xbox in a test: what goes to
    /// `https://NAME.xboxlive.com/` goes to `address/NAME/`.
    pub fn at(self, address: &str) -> Xbox {
        Xbox { stand_in: Some(address.trim_end_matches('/').to_string()), ..self }
    }

    pub(crate) fn request(&self, method: &str, host: &str, path: &str) -> Result<Request, Error> {
        let address = match &self.stand_in {
            None => format!("https://{host}.xboxlive.com/{path}"),
            Some(address) => format!("{address}/{host}/{path}"),
        };
        let wrong = |error| Error::Refused(format!("{error:?}"));
        let request = Request::new(method, &address).and_then(|request| request.header("Accept", "application/json")).map_err(wrong)?;
        if in_the_open(request.url()) {
            return Err(Error::Refused("the scores of a player go over https:// only".into()));
        }
        Ok(request)
    }

    fn send(&self, request: &Request) -> Result<Response, Error> {
        client::send(request, &self.options).map_err(|error| Error::Unavailable(format!("{error:?}")))
    }

    /// One step of the sign-in: a token for a token.
    fn exchange(&self, host: &str, path: &str, party: &str, properties: Vec<(&str, Value)>) -> Result<Value, Error> {
        let body = object(vec![("RelyingParty", string(party)), ("TokenType", string("JWT")), ("Properties", object(properties))]);
        let request = with(self.request("POST", host, path)?, &[("x-xbl-contract-version", "1"), ("Content-Type", "application/json")])?;
        let response = self.send(&request.body(json::encode(&body).as_bytes()))?;
        if response.status != 200 {
            return Err(no_entry(&response));
        }
        read(&response.body).ok_or_else(no_sense)
    }

    fn sign_in(&self) -> Result<Session, Error> {
        let access = (self.source)().map_err(Error::Unavailable)?.filter(|access| !access.is_empty()).ok_or(Error::NotSignedIn)?;
        let ticket = vec![("AuthMethod", string("RPS")), ("SiteName", string("user.auth.xboxlive.com")), ("RpsTicket", string(&format!("d={access}")))];
        let user = self.exchange("user.auth", "user/authenticate", "http://auth.xboxlive.com", ticket)?;
        let user = string(token(&user).ok_or_else(no_sense)?);
        let who = vec![("SandboxId", string(&self.sandbox)), ("UserTokens", Value::Array(vec![user]))];
        let xbox = self.exchange("xsts.auth", "xsts/authorize", "http://xboxlive.com", who)?;
        read_session(&xbox).ok_or_else(no_sense)
    }

    fn hold(&self) -> MutexGuard<'_, Option<Session>> {
        self.session.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// The session now. `ended` is one that Xbox refused: when it is the current
    /// one still, there is a new sign-in. Many calls at once make one, not one each.
    fn session(&self, ended: Option<&Session>) -> Result<Session, Error> {
        let mut current = self.hold();
        if let Some(session) = current.as_ref().filter(|session| ended.is_none_or(|ended| ended.header != session.header)) {
            return Ok(session.clone());
        }
        *current = None;
        let session = self.sign_in()?;
        *current = Some(session.clone());
        Ok(session)
    }

    /// Sends what `make` makes for the id of the player, and once more with a new
    /// token after a 401. The answer, whatever its status, and that id.
    fn call(&self, make: &dyn Fn(&str) -> Result<Request, Error>) -> Result<(String, Response), Error> {
        let session = self.session(None)?;
        let id = session.player.id.clone();
        let request = make(&id)?;
        let signed = |session: &Session| self.send(&with(request.clone(), &[("Authorization", &session.header)])?);
        let answer = signed(&session)?;
        if answer.status != 401 {
            return Ok((id, answer));
        }
        let session = self.session(Some(&session))?;
        if session.player.id != id {
            return Err(Error::NotAllowed("another player is signed in".into()));
        }
        let answer = signed(&session)?;
        if answer.status == 401 {
            // The next call signs in again: the person may have done something about it by then.
            self.hold().take_if(|current| current.header == session.header);
        }
        Ok((id, answer))
    }

    /// Brings an achievement to at least this percentage. Whether that changed anything.
    fn raise(&self, achievement: &str, percent: u32) -> Result<bool, Error> {
        let achievement = checked(achievement)?;
        let (_, answer) = self.call(&|id| {
            let change = object(vec![("id", string(achievement)), ("percentComplete", Value::Number(f64::from(percent)))]);
            let body = object(vec![
                ("action", string("progressUpdate")),
                ("serviceConfigId", string(&self.scid)),
                ("titleId", Value::Number(f64::from(self.title))),
                ("userId", string(id)),
                ("achievements", Value::Array(vec![change])),
            ]);
            let request = self.request("POST", "achievements", &format!("users/xuid({id})/achievements/{}/update", self.scid))?;
            let request = with(request, &[("x-xbl-contract-version", "2"), ("Content-Type", "application/json")])?;
            Ok(request.body(json::encode(&body).as_bytes()))
        })?;
        match answer.status {
            200 => Ok(true),
            // It has as much already, or more.
            304 => Ok(false),
            status => Err(refused(status)),
        }
    }

    fn total(&self, achievement: &str) -> Option<u32> {
        self.steps.iter().find(|(id, _)| id == achievement).map(|(_, total)| *total)
    }

    fn read_achievement(&self, value: &Value) -> Option<Achievement> {
        let state = text(value, "progressState")?;
        let unlocked = state.eq_ignore_ascii_case("achieved");
        if !unlocked && !["inprogress", "notstarted"].iter().any(|known| state.eq_ignore_ascii_case(known)) {
            return None;
        }
        let id = text(value, "id")?.to_string();
        let Some(Value::Bool(secret)) = value.get("isSecret") else { return None };
        let percent = if unlocked { 100 } else { percent(value.get("progression")?)? };
        let steps = self.total(&id).map_or(0, |total| steps_of(percent, total));
        Some(Achievement { id, unlocked, hidden: *secret && !unlocked, steps })
    }
}

fn with(request: Request, fields: &[(&str, &str)]) -> Result<Request, Error> {
    let all = fields.iter().try_fold(request, |request, (name, value)| request.header(name, value));
    all.map_err(|error| Error::Refused(format!("{error:?}")))
}

/// The value in a 200.
fn yes(answer: &Response) -> Result<Value, Error> {
    if answer.status == 200 { read(&answer.body).ok_or_else(no_sense) } else { Err(refused(answer.status)) }
}

fn list<'a>(value: &'a Value, name: &str) -> Result<&'a [Value], Error> {
    match value.get(name) {
        Some(Value::Array(all)) => Ok(all),
        _ => Err(no_sense()),
    }
}

impl Games for Xbox {
    fn player(&self) -> Result<Player, Error> {
        Ok(self.session(None)?.player)
    }

    /// Always `Refused`: Microsoft's pages describe no web call that sets a score.
    fn post_score(&self, _board: &str, _score: i64) -> Result<bool, Error> {
        Err(Error::Refused("Microsoft documents no web call that sets a score".into()))
    }

    fn unlock(&self, achievement: &str) -> Result<Progress, Error> {
        Ok(Progress { unlocked_now: self.raise(achievement, 100)?, steps: self.total(achievement) })
    }

    fn reach(&self, achievement: &str, steps: u32) -> Result<Progress, Error> {
        let total = self.total(checked(achievement)?).ok_or_else(|| Error::Refused("not one of the achievements with steps".into()))?;
        let percent = percent_of(steps, total);
        // Xbox takes 1 to 100.
        let changed = percent > 0 && self.raise(achievement, percent)?;
        Ok(Progress { unlocked_now: changed && percent == 100, steps: changed.then(|| steps.min(total)) })
    }

    fn achievements(&self) -> Result<Vec<Achievement>, Error> {
        let mut found = Vec::new();
        let mut next = String::new();
        for _ in 0..MAX_PAGES {
            let (_, answer) = self.call(&|id| {
                let request = self.request("GET", "achievements", &format!("users/xuid({id})/achievements?titleId={}{next}", self.title))?;
                with(request, &[("x-xbl-contract-version", "2")])
            })?;
            let value = yes(&answer)?;
            for item in list(&value, "achievements")? {
                found.push(self.read_achievement(item).ok_or_else(no_sense)?);
            }
            match value.get("pagingInfo").and_then(|paging| paging.get("continuationToken")) {
                None | Some(Value::Null) => return Ok(found),
                Some(token) => next = format!("&continuationToken={}", escaped(token.as_str().ok_or_else(no_sense)?)),
            }
        }
        Err(Error::Unavailable("a list of achievements that has no end".into()))
    }

    fn scores(&self, board: &str, span: Span, among: Among, places: Places, limit: usize) -> Result<Vec<Score>, Error> {
        let board = checked(board)?;
        if span != Span::Ever {
            return Err(Error::Refused("Microsoft documents no board of a day or a week".into()));
        }
        let limit = limit.clamp(1, MAX_SCORES);
        let (id, answer) = self.call(&|id| {
            let around = if places == Places::Around { format!("&skipToUser={id}") } else { String::new() };
            let path = match among {
                Among::Everyone => format!("scids/{}/leaderboards/{board}?maxItems={limit}{around}", self.scid),
                Among::Friends => {
                    let sort = if self.lowest_first.iter().any(|low| low == board) { "ascending" } else { "descending" };
                    format!("users/xuid({id})/scids/{}/stats/{board}/people/all?maxItems={limit}&sort={sort}{around}", self.scid)
                }
            };
            with(self.request("GET", "leaderboards", &path)?, &[("X-RequestedServiceVersion", "1")])
        })?;
        let value = yes(&answer)?;
        let scores: Option<Vec<Score>> = list(&value, "userList")?.iter().take(limit).map(read_score).collect();
        let scores = scores.ok_or_else(no_sense)?;
        // The pages don't say what a board answers around a player who is not on it.
        let without = places == Places::Around && scores.iter().all(|score| score.player.id != id);
        Ok(if without { Vec::new() } else { scores })
    }
}
