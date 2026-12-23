// Copyright 2026 Open Rattle contributors
// SPDX-License-Identifier: Apache-2.0

//! A stand-in for Xbox on this machine, written from Microsoft's pages, with
//! one player who is signed in, and the tests that run against it.

use crate::outbox::{Deed, Outbox};
use crate::xbox::{Title, Xbox, RETAIL};
use crate::{Achievement, Among, Error, Games, Places, Player, Progress, Score, Span};
use client::Options;
use json::Value;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

const SCID: &str = "00000000-0000-0000-0000-0000694f5acb";
const TITLE: Title = Title { scid: SCID, id: 1_766_808_267, sandbox: RETAIL, steps: &[("2", 10), ("3", 1000), ("4", 3)], lowest_first: &["lap"] };

struct Model {
    /// The access token of the Microsoft account that is good now.
    access: String,
    player: &'static str,
    /// How many tokens for Xbox there were: the last one is good.
    signed_in: u32,
    /// Percent of each achievement.
    achievements: BTreeMap<String, u64>,
    /// Answers to give instead of the real ones.
    says: Vec<(u16, String)>,
    asked: Vec<String>,
}

struct Stand {
    address: String,
    model: Arc<Mutex<Model>>,
}

struct Asked {
    line: String,
    fields: BTreeMap<String, String>,
    body: String,
}

fn read(stream: &mut TcpStream) -> Option<Asked> {
    let mut lines = BufReader::new(stream);
    let mut line = String::new();
    lines.read_line(&mut line).ok()?;
    let mut fields = BTreeMap::new();
    loop {
        let mut field = String::new();
        lines.read_line(&mut field).ok()?;
        let Some((name, value)) = field.trim().split_once(':') else { break };
        fields.insert(name.to_ascii_lowercase(), value.trim().to_string());
    }
    let length = fields.get("content-length").map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    lines.read_exact(&mut body).ok()?;
    Some(Asked { line: line.strip_suffix(" HTTP/1.1\r\n")?.to_string(), fields, body: String::from_utf8(body).unwrap() })
}

impl Model {
    fn token(&self) -> String {
        format!("XBL3.0 x=77;x.{}", self.signed_in)
    }

    fn answer(&mut self, asked: &Asked) -> (u16, String) {
        let field = |name: &str| asked.fields.get(name).map_or("", String::as_str);
        let body = json::decode(&asked.body).unwrap_or(Value::Null);
        self.asked.push(asked.line.clone());
        assert_eq!(field("accept"), "application/json");
        let signs_in = asked.line.contains(".auth/");
        if signs_in {
            assert_eq!((field("x-xbl-contract-version"), field("content-type"), field("authorization")), ("1", "application/json", ""));
        } else if field("authorization") != self.token() {
            return (401, String::new());
        }
        if !self.says.is_empty() {
            return self.says.remove(0);
        }
        if asked.line == "POST /user.auth/user/authenticate" {
            let expected = r#"{"RelyingParty":"http://auth.xboxlive.com","TokenType":"JWT","Properties":{"AuthMethod":"RPS","SiteName":"user.auth.xboxlive.com","RpsTicket":"d=ACCESS"}}"#;
            if asked.body != expected.replace("ACCESS", &self.access) {
                return (401, String::new());
            }
            return (200, r#"{"IssueInstant":"2021-06-08T23:45:50.2531302Z","NotAfter":"2021-06-22T23:45:50.2531302Z","Token":"d=user","DisplayClaims":{"xui":[{"uhs":"77"}]}}"#.into());
        }
        if asked.line == "POST /xsts.auth/xsts/authorize" {
            assert_eq!(asked.body, r#"{"RelyingParty":"http://xboxlive.com","TokenType":"JWT","Properties":{"SandboxId":"RETAIL","UserTokens":["d=user"]}}"#);
            self.signed_in += 1;
            return (200, session(&format!("x.{}", self.signed_in), &format!(r#"{{"agg":"Adult","gtg":"Ann","xid":"{}","uhs":"77"}}"#, self.player)));
        }
        let mine = format!("/achievements/users/xuid({})/achievements", self.player);
        if asked.line == format!("POST {mine}/{SCID}/update") {
            assert_eq!((field("x-xbl-contract-version"), field("content-type")), ("2", "application/json"));
            let Some(Value::Array(changes)) = body.get("achievements") else { panic!() };
            let [change] = changes.as_slice() else { panic!() };
            let (id, percent) = (change.get("id").unwrap().as_str().unwrap(), change.get("percentComplete").unwrap().as_f64().unwrap());
            let expected = r#"{"action":"progressUpdate","serviceConfigId":"SCID","titleId":1766808267,"userId":"PLAYER","achievements":[{"id":"CHANGED","percentComplete":PERCENT}]}"#;
            let expected = expected.replace("SCID", SCID).replace("PLAYER", self.player).replace("CHANGED", id).replace("PERCENT", &percent.to_string());
            assert_eq!(asked.body, expected);
            assert!((1.0..=100.0).contains(&percent));
            let had = self.achievements.entry(id.into()).or_default();
            if percent as u64 <= *had {
                return (304, String::new());
            }
            *had = percent as u64;
            return (200, String::new());
        }
        (404, String::new())
    }
}

/// The answer of the last step of the sign-in.
fn session(token: &str, claims: &str) -> String {
    format!(r#"{{"IssueInstant":"2022-07-02T20:00:29.3191631Z","NotAfter":"2022-07-03T04:00:29.3191631Z","Token":"{token}","DisplayClaims":{{"xui":[{claims}]}}}}"#)
}

impl Stand {
    fn new() -> Stand {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let model = Model { access: "good".into(), player: "2814", signed_in: 0, achievements: BTreeMap::new(), says: Vec::new(), asked: Vec::new() };
        let model = Arc::new(Mutex::new(model));
        let served = model.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let Some(asked) = read(&mut stream) else { continue };
                let (status, body) = served.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).answer(&asked);
                let _ = write!(stream, "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            }
        });
        Stand { address, model }
    }

    /// The game of a player whose sign-in gives the token that is good at that moment.
    fn game(&self) -> Xbox {
        let model = self.model.clone();
        self.with(move || Ok(Some(model.lock().unwrap().access.clone())))
    }

    fn with(&self, source: impl Fn() -> Result<Option<String>, String> + Send + Sync + 'static) -> Xbox {
        Xbox::new(&TITLE, source, Options::default()).unwrap().at(&self.address)
    }

    /// The same, signed in already.
    fn ready(&self) -> Xbox {
        let game = self.game();
        game.player().unwrap();
        self.asked();
        game
    }

    fn says(&self, status: u16, body: &str) {
        self.model.lock().unwrap().says.push((status, body.to_string()));
    }

    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut self.model.lock().unwrap().asked)
    }
}

fn no_sense() -> Error {
    Error::Unavailable("an answer that Microsoft does not document".into())
}

const USER: &str = "POST /user.auth/user/authenticate";
const XSTS: &str = "POST /xsts.auth/xsts/authorize";
const UPDATE: &str = "POST /achievements/users/xuid(2814)/achievements/00000000-0000-0000-0000-0000694f5acb/update";

#[test]
fn one_sign_in_serves_many_calls() {
    let stand = Stand::new();
    let game = stand.game();
    assert_eq!(game.player(), Ok(Player { id: "2814".into(), name: "Ann".into() }));
    game.unlock("1").unwrap();
    assert_eq!(game.player().unwrap().id, "2814");
    assert_eq!(stand.asked(), [USER, XSTS, UPDATE]);
    // Many at once wait for one sign-in.
    let game = stand.game();
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| game.player().unwrap());
        }
    });
    assert_eq!(stand.asked(), [USER, XSTS]);
}

#[test]
fn each_part_of_xbox_has_its_host() {
    let game = Xbox::new(&TITLE, || Ok(None), Options::default()).unwrap();
    let request = game.request("GET", "leaderboards", "scids/x?y=1").unwrap();
    assert_eq!((request.url().secure, request.url().host.as_str()), (true, "leaderboards.xboxlive.com"));
    assert!(request.to_bytes().starts_with(b"GET /scids/x?y=1 HTTP/1.1\r\n"));
}

#[test]
fn achievements_are_changed_as_documented() {
    let stand = Stand::new();
    let game = stand.ready();
    assert_eq!(game.unlock("1"), Ok(Progress { unlocked_now: true, steps: None }));
    assert_eq!(game.unlock("1"), Ok(Progress { unlocked_now: false, steps: None }));
    assert_eq!(game.reach("2", 4), Ok(Progress { unlocked_now: false, steps: Some(4) }));
    assert_eq!(stand.model.lock().unwrap().achievements["2"], 40);
    assert_eq!(game.reach("2", 3), Ok(Progress { unlocked_now: false, steps: None }));
    assert_eq!(game.reach("2", 12), Ok(Progress { unlocked_now: true, steps: Some(10) }));
    assert_eq!(game.reach("2", 10), Ok(Progress { unlocked_now: false, steps: None }));
    assert_eq!(game.unlock("2"), Ok(Progress { unlocked_now: false, steps: Some(10) }));
    // Never 100 before the last step.
    assert_eq!(game.reach("3", 999), Ok(Progress { unlocked_now: false, steps: Some(999) }));
    assert_eq!(stand.model.lock().unwrap().achievements["3"], 99);
    assert_eq!(stand.asked().len(), 8);
    // Less than one percent is nothing that Xbox could keep.
    assert_eq!(game.reach("3", 9), Ok(Progress { unlocked_now: false, steps: None }));
    assert_eq!(game.reach("1", 1), Err(Error::Refused("not one of the achievements with steps".into())));
    assert_eq!(stand.asked(), Vec::<String>::new());
}

#[test]
fn the_body_of_a_change_is_the_documented_one() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let answers = [r#"{"Token":"u"}"#.to_string(), session("x", r#"{"xid":"2810000000000000","uhs":"h"}"#), String::new()];
        let mut last = String::new();
        for body in answers {
            let (mut stream, _) = listener.accept().unwrap();
            last = read(&mut stream).unwrap().body;
            write!(stream, "HTTP/1.1 200 x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
        last
    });
    let game = Xbox::new(&TITLE, || Ok(Some("good".into())), Options::default()).unwrap().at(&address);
    assert_eq!(game.unlock("7"), Ok(Progress { unlocked_now: true, steps: None }));
    let expected = r#"{"action":"progressUpdate","serviceConfigId":"00000000-0000-0000-0000-0000694f5acb","titleId":1766808267,"userId":"2810000000000000","achievements":[{"id":"7","percentComplete":100}]}"#;
    assert_eq!(served.join().unwrap(), expected);
}

fn page(items: &str, next: &str) -> String {
    format!(r#"{{"achievements":[{items}],"pagingInfo":{{"continuationToken":{next},"totalRecords":1}}}}"#)
}

fn item(id: &str, state: &str, secret: &str, progression: &str) -> String {
    format!(r#"{{"id":"{id}","serviceConfigId":"{SCID}","progressState":"{state}","isSecret":{secret},"progression":{progression}}}"#)
}

fn percent(current: &str, target: &str) -> String {
    format!(r#"{{"requirements":[{{"id":"r","current":{current},"target":{target}}}],"timeUnlocked":"0001-01-01T00:00:00Z"}}"#)
}

#[test]
fn achievements_are_read_to_the_end() {
    let stand = Stand::new();
    let game = stand.ready();
    stand.says(200, &page(&[item("1", "Achieved", "true", r#"{"requirements":null}"#), item("2", "achieved", "false", "{}")].join(","), "\"/+&\""));
    stand.says(200, &page(&[item("2", "InProgress", "true", &percent("\"40\"", "\"100\"")), item("3", "inProgress", "false", &percent("\"99\"", "\"100\""))].join(","), "\"y\""));
    let rest = [
        item("4", "InProgress", "false", &percent("33", "100")),
        item("2", "NotStarted", "false", &percent("null", "\"100\"")),
        // A requirement of its own kind is not one of percent.
        item("2", "InProgress", "false", &percent("\"40\"", "\"5000\"")),
        item("2", "NotStarted", "false", r#"{"requirements":[]}"#),
        item("2", "InProgress", "false", r#"{"requirements":null}"#),
        item("9", "InProgress", "false", &percent("\"40\"", "\"100\"")),
        item("2", "InProgress", "false", &percent("\"400\"", "\"100\"")),
    ];
    stand.says(200, &page(&rest.join(","), "null"));
    let one = |id: &str, unlocked, hidden, steps| Achievement { id: id.into(), unlocked, hidden, steps };
    let expected = [
        one("1", true, false, 0),
        one("2", true, false, 10),
        one("2", false, true, 4),
        one("3", false, false, 990),
        one("4", false, false, 1),
        one("2", false, false, 0),
        one("2", false, false, 0),
        one("2", false, false, 0),
        one("2", false, false, 0),
        one("9", false, false, 0),
        one("2", false, false, 10),
    ];
    assert_eq!(game.achievements().unwrap(), expected);
    let list = "GET /achievements/users/xuid(2814)/achievements?titleId=1766808267";
    assert_eq!(stand.asked(), [list.to_string(), format!("{list}&continuationToken=%2F%2B%26"), format!("{list}&continuationToken=y")]);
    // A part is no answer, a state nobody knows is no achievement, and pages end.
    stand.says(200, &page("", "\"y\""));
    stand.says(500, "");
    assert_eq!(game.achievements(), Err(Error::Unavailable("status 500".into())));
    let wrong = [
        item("2", "Invalid", "false", "{}"),
        item("2", "InProgress", "\"no\"", "{}"),
        item("2", "InProgress", "false", r#"{"requirements":7}"#),
        item("2", "InProgress", "false", &percent("\"-1\"", "\"100\"")),
        item("2", "InProgress", "false", &percent("\"x\"", "\"100\"")),
        "7".into(),
    ];
    for item in wrong {
        stand.says(200, &page(&item, "null"));
        assert_eq!(game.achievements(), Err(no_sense()), "{item}");
    }
    for body in ["", "{}", "[]", r#"{"achievements":7}"#, r#"{"achievements":[],"pagingInfo":{"continuationToken":7}}"#] {
        stand.says(200, body);
        assert_eq!(game.achievements(), Err(no_sense()), "{body}");
    }
    for _ in 0..20 {
        stand.says(200, &page("", "\"y\""));
    }
    assert_eq!(game.achievements(), Err(Error::Unavailable("a list of achievements that has no end".into())));
}

fn board(entries: &[&str]) -> String {
    format!(r#"{{"pagingInfo":null,"leaderboardInfo":{{"displayName":"Kills","totalCount":3}},"userList":[{}]}}"#, entries.join(","))
}

#[test]
fn a_board_is_read_as_documented() {
    let stand = Stand::new();
    let game = stand.ready();
    let read = |board: &str, among, places, limit| game.scores(board, Span::Ever, among, places, limit);
    let entries = [
        r#"{"gamertag":"Bo","xuid":1234567890123444,"percentile":0.64,"rank":15000,"values":[1000,47]}"#,
        r#"{"gamertag":"Cy","xuid":"2814","percentile":1.0,"rank":"2","values":["-47"]}"#,
        r#"{"gamertag":"Di","percentile":55.00,"rank":3,"value":1219,"xuid":3}"#,
    ];
    let one = |id: &str, name: &str, rank, score, text: &str| Score { player: Player { id: id.into(), name: name.into() }, rank: Some(rank), score, text: text.into() };
    let expected = vec![one("1234567890123444", "Bo", 15000, 1000, "1000"), one("2814", "Cy", 2, -47, "-47"), one("3", "Di", 3, 1219, "1219")];
    stand.says(200, &board(&entries));
    assert_eq!(read("Kills", Among::Everyone, Places::Top, 10), Ok(expected.clone()));
    stand.says(200, &board(&entries));
    assert_eq!(read("Kills", Among::Everyone, Places::Around, 10), Ok(expected));
    // Around a player who is not there is nobody, whatever the board answers.
    stand.says(200, &board(&entries[2..]));
    assert_eq!(read("Kills", Among::Friends, Places::Around, 10), Ok(vec![]));
    stand.says(200, &board(&[entries[2]; 40]));
    assert_eq!(read("lap", Among::Friends, Places::Top, 1000).unwrap().len(), 25);
    stand.says(200, &board(&[]));
    assert_eq!(read("Kills", Among::Everyone, Places::Top, 0), Ok(vec![]));
    let expected = [
        "GET /leaderboards/scids/SCID/leaderboards/Kills?maxItems=10",
        "GET /leaderboards/scids/SCID/leaderboards/Kills?maxItems=10&skipToUser=2814",
        "GET /leaderboards/users/xuid(2814)/scids/SCID/stats/Kills/people/all?maxItems=10&sort=descending&skipToUser=2814",
        "GET /leaderboards/users/xuid(2814)/scids/SCID/stats/lap/people/all?maxItems=25&sort=ascending",
        "GET /leaderboards/scids/SCID/leaderboards/Kills?maxItems=1",
    ];
    assert_eq!(stand.asked(), expected.map(|line| line.replace("SCID", SCID)));
    let wrong = [
        r#"{"xuid":1,"rank":0,"value":1}"#,
        r#"{"xuid":1,"rank":-1,"value":1}"#,
        r#"{"xuid":1,"value":1}"#,
        r#"{"rank":1,"value":1}"#,
        r#"{"xuid":-1,"rank":1,"value":1}"#,
        r#"{"xuid":9007199254740992,"rank":1,"value":1}"#,
        r#"{"xuid":1,"rank":1}"#,
        r#"{"xuid":1,"rank":1,"value":1.5}"#,
        r#"{"xuid":1,"rank":1,"value":"1,000"}"#,
        r#"{"xuid":1,"rank":1,"values":[]}"#,
        r#"{"xuid":1,"rank":1,"values":7,"value":1}"#,
    ];
    for entry in wrong {
        stand.says(200, &board(&[entry]));
        assert_eq!(read("Kills", Among::Everyone, Places::Top, 1), Err(no_sense()), "{entry}");
    }
    for body in ["", "{}", r#"{"userList":7}"#] {
        stand.says(200, body);
        assert_eq!(read("Kills", Among::Everyone, Places::Top, 1), Err(no_sense()), "{body}");
    }
}

#[test]
fn what_is_not_documented_is_refused_and_not_sent() {
    let stand = Stand::new();
    let game = stand.ready();
    assert_eq!(game.post_score("Kills", 1), Err(Error::Refused("Microsoft documents no web call that sets a score".into())));
    for span in [Span::Day, Span::Week] {
        let answer = game.scores("Kills", span, Among::Everyone, Places::Top, 1);
        assert_eq!(answer, Err(Error::Refused("Microsoft documents no board of a day or a week".into())));
    }
    // An id that would lead elsewhere is not sent.
    for id in ["", "../x", "a/b", "a?b", "a b", "a%2F", &"a".repeat(257)] {
        let wrong = Error::Refused("an id that is not one of Xbox".into());
        assert_eq!(game.unlock(id), Err(wrong.clone()));
        assert_eq!(game.reach(id, 1), Err(wrong.clone()));
        assert_eq!(game.scores(id, Span::Ever, Among::Everyone, Places::Top, 1), Err(wrong));
    }
    assert_eq!(stand.asked(), Vec::<String>::new());
    let long = format!("{SCID}0");
    for scid in ["", "a/b", "00000000-0000-0000-0000-0000694f5ac/", "00000000-0000-0000-0000-0000694f5acg", "0000000000000000000000000000694f5acb", &long] {
        let made = Xbox::new(&Title { scid, ..TITLE }, || Ok(None), Options::default());
        assert_eq!(made.err(), Some(Error::Refused("a SCID that is no GUID".into())), "{scid}");
    }
}

#[test]
fn xbox_says_why_it_refuses() {
    let stand = Stand::new();
    let game = stand.ready();
    let refused = |status| {
        stand.says(status, "");
        game.unlock("1").unwrap_err()
    };
    for status in [400, 404, 410] {
        assert_eq!(refused(status), Error::Refused(format!("status {status}")));
    }
    assert_eq!(refused(403), Error::NotAllowed("status 403".into()));
    for status in [201, 301, 307, 406, 408, 429, 500, 503] {
        assert_eq!(refused(status), Error::Unavailable(format!("status {status}")));
    }
    stand.says(304, "");
    assert_eq!(game.achievements(), Err(Error::Unavailable("status 304".into())));
}

#[test]
fn a_sign_in_that_fails_is_never_a_no_to_a_deed() {
    let stand = Stand::new();
    let game = stand.game();
    let coded = |code: u32| {
        stand.says(401, &format!(r#"{{"Identity":"0","XErr":{code},"Message":""}}"#));
        game.unlock("1").unwrap_err()
    };
    for code in [0x8015_DC22, 0x8015_DC26] {
        assert_eq!(coded(code), Error::NotSignedIn);
    }
    for code in [0x8015_DC31, 0x8015_DC32] {
        assert_eq!(coded(code), Error::Unavailable(format!("Xbox can sign in nobody now ({code:#X})")));
    }
    assert_eq!(coded(0x8015_DC12), Error::NotAllowed("this account or this app may not use the sandbox (0x8015DC12)".into()));
    for code in [0x8015_DC03, 0x8015_DC05, 0x8015_DC09, 0x8015_DC0C, 0x8015_DC10, 0x8015_DC13] {
        assert_eq!(coded(code), Error::NotAllowed(format!("the player has to settle something with the account at https://xbox.com first ({code:#X})")));
    }
    assert_eq!(coded(0x8015_DC27), Error::NotAllowed("the sign-in to Xbox: 0x8015DC27".into()));
    let plain = |status| {
        stand.says(status, "<html>");
        game.unlock("1").unwrap_err()
    };
    assert_eq!(plain(401), Error::NotSignedIn);
    for status in [400, 403] {
        assert_eq!(plain(status), Error::NotAllowed(format!("the sign-in to Xbox: status {status}")));
    }
    for status in [404, 429, 500, 307] {
        assert_eq!(plain(status), Error::Unavailable(format!("the sign-in to Xbox: status {status}")));
    }
    for body in ["", "{}", r#"{"Token":7}"#, r#"{"Token":""}"#, r#"{"Token":"a b"}"#, r#"{"Token":"a\r\nX: y"}"#] {
        stand.says(200, body);
        assert_eq!(plain_after(&game), no_sense(), "{body}");
    }
    let good = r#"{"xid":"1","uhs":"2"}"#;
    let two = format!("{good},{good}");
    let wrong = ["", &two, r#"{"xid":"1"}"#, r#"{"uhs":"2"}"#, r#"{"xid":"","uhs":"2"}"#, r#"{"xid":"1)/x","uhs":"2"}"#, r#"{"xid":"a","uhs":"2"}"#, r#"{"xid":1,"uhs":"2"}"#, r#"{"xid":"1","uhs":"2;3"}"#];
    for claims in wrong {
        stand.says(200, r#"{"Token":"u"}"#);
        stand.says(200, &session("x", claims));
        assert_eq!(plain_after(&game), no_sense(), "{claims}");
    }
    assert_eq!(stand.model.lock().unwrap().signed_in, 0);
}

fn plain_after(game: &Xbox) -> Error {
    game.unlock("1").unwrap_err()
}

#[test]
fn an_ended_token_is_renewed_and_an_ended_sign_in_is_told() {
    let stand = Stand::new();
    let game = stand.ready();
    stand.model.lock().unwrap().signed_in = 5;
    assert_eq!(game.unlock("1"), Ok(Progress { unlocked_now: true, steps: None }));
    assert_eq!(stand.asked(), [UPDATE, USER, XSTS, UPDATE]);
    // Refused twice: the sign-in is over, and the next call begins with a new one.
    let lost = r#"{"xid":"2814","uhs":"77"}"#;
    stand.model.lock().unwrap().signed_in = 9;
    stand.says(200, r#"{"Token":"u"}"#);
    stand.says(200, &session("old", lost));
    assert_eq!(game.unlock("1"), Err(Error::NotSignedIn));
    stand.asked();
    assert_eq!(game.unlock("9"), Ok(Progress { unlocked_now: true, steps: None }));
    assert_eq!(stand.asked(), [USER, XSTS, UPDATE]);
    // Another player by now: nothing of the one before goes to them.
    stand.model.lock().unwrap().player = "3000";
    stand.model.lock().unwrap().signed_in = 20;
    assert_eq!(game.unlock("8"), Err(Error::NotAllowed("another player is signed in".into())));
    assert!(!stand.model.lock().unwrap().achievements.contains_key("8"));
    assert_eq!(game.player().unwrap().id, "3000");
    stand.asked();

    assert_eq!(stand.with(|| Ok(Some("other".into()))).unlock("1"), Err(Error::NotSignedIn));
    assert_eq!(stand.asked(), [USER]);
    for none in [None, Some(String::new())] {
        assert_eq!(stand.with(move || Ok(none.clone())).player(), Err(Error::NotSignedIn));
    }
    assert_eq!(stand.with(|| Err("later".into())).player(), Err(Error::Unavailable("later".into())));
    assert_eq!(stand.asked(), Vec::<String>::new());
    assert!(matches!(stand.game().at(&super::nowhere()).player(), Err(Error::Unavailable(_))));
    let open = stand.game().at("http://games.example");
    assert_eq!(open.player(), Err(Error::Refused("the scores of a player go over https:// only".into())));
}

#[test]
fn the_outbox_keeps_a_score_from_xbox_no_longer_than_one_answer() {
    let stand = Stand::new();
    let folder = std::env::temp_dir().join(format!("rattle-games-xbox-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let outbox = Outbox::open(&folder, "2814").unwrap();
    let (score, unlock) = (Deed::Score { board: "Kills".into(), score: 7 }, Deed::Unlock { achievement: "1".into() });
    outbox.add(score.clone()).unwrap();
    outbox.add(unlock.clone()).unwrap();
    stand.says(403, "");
    let game = stand.game();
    let sent = outbox.send(&game);
    assert!(matches!(sent, Err(Error::NotAllowed(_))), "{sent:?}");
    assert_eq!(outbox.waiting().len(), 2);
    let sent = outbox.send(&game).unwrap();
    assert_eq!((sent.done, sent.stopped), (vec![unlock], None));
    assert_eq!(sent.refused, [(score, "Microsoft documents no web call that sets a score".to_string())]);
    assert_eq!(outbox.waiting(), []);
    std::fs::remove_dir_all(&folder).unwrap();
}
