//! Who may reach the engine besides a signed-in browser: this user's torrential, which sends the
//! token the engine writes for it when it starts, and a TV that plays a cast or ffmpeg, which keep
//! no cookie and fetch their one file through a grant in the URL. It also says where the engine
//! listens.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use sha2::{Digest, Sha256};
use tokio::sync::watch;
use torrential_core::{Error, TorrentId};

use super::accounts::{Session, Tries};
use super::names::{Names, Tailnet};
use crate::config::Exposure;

/// Tokens that open nothing one address may offer in a minute, in cookies or to the command line's
/// route, before the engine checks none from it until the minute ends. A browser whose session
/// ended offers its old cookie a few times before it shows the sign-in page.
const MISSES_PER_MINUTE: u32 = 30;
/// Where a cast grant's file is served.
pub const CAST: &str = "/cast/";

/// Who sent a request, which decides what it may reach.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Asker {
    /// This user's torrential, with the token the engine wrote for it. Everything.
    Local,
    /// A browser signed in to an account.
    Signed(Session),
    /// A TV playing a cast: the one file its grant names.
    Cast(Granted),
    /// Prowlarr, with its key: its routes under `/prowlarr/` alone.
    Prowlarr,
    /// Anyone else: the sign-in page and nothing more. `expired` when it holds the cookie of a
    /// phone or TV paired before accounts.
    Stranger { expired: bool },
}

/// The file a cast grant serves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Granted {
    pub id: TorrentId,
    pub index: u32,
    key: Key,
}

/// Where the engine listens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reach {
    /// 127.0.0.1 only, before the first account.
    Loopback,
    /// Every address, once an account exists or while a TV plays a cast, and always on a server.
    Network,
}

/// 32 random bytes, which a cookie or a URL carries as 64 hex digits.
pub(crate) struct Token(pub(super) [u8; 32]);

impl Token {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut bytes = [0; 32];
        random(&mut bytes)?;
        Ok(Self(bytes))
    }

    pub(crate) fn parse(hex: &str) -> Option<Self> {
        let digits = hex.as_bytes();
        if digits.len() != 64 {
            return None;
        }
        let mut bytes = [0; 32];
        for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        }
        Some(Self(bytes))
    }

    pub(crate) fn hex(&self) -> String {
        hex(&self.0)
    }

    pub(crate) fn key(&self) -> Key {
        Key(Sha256::digest(self.0).into())
    }
}

/// The SHA-256 of a token: all the engine keeps of it. Looking a token up by its hash means the
/// time a lookup takes says nothing about the tokens the engine holds.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Key(pub(super) [u8; 32]);

pub(crate) fn random(bytes: &mut [u8]) -> Result<(), Error> {
    getrandom::fill(bytes).map_err(|e| Error::internal(format!("cannot read random bytes: {e}")))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

struct Grant {
    id: TorrentId,
    index: u32,
    path: String,
    /// A TV's, which reaches the engine over the network, and not ffmpeg's on this machine.
    cast: bool,
}

struct State {
    /// Whether anyone has an account yet.
    accounts: bool,
    grants: HashMap<Key, Grant>,
    /// Tokens that opened nothing, by address.
    misses: Tries,
    names: Names,
    tailnet: Option<Tailnet>,
    /// Why the engine's last try to listen on the home network failed, or `None` after one that
    /// worked.
    refused: Option<io::ErrorKind>,
    exposure: Exposure,
}

/// The names devices reach this machine by, and how it faces the network, which the HTTP guard
/// reads once for each request.
pub struct Addressing {
    /// The .local name.
    pub local: Option<String>,
    /// The MagicDNS name on the tailnet.
    pub tailnet: Option<String>,
    pub exposure: Exposure,
}

impl State {
    fn reach(&self) -> Reach {
        let casting = self.grants.values().any(|grant| grant.cast);
        if self.accounts || casting || self.exposure.server { Reach::Network } else { Reach::Loopback }
    }

    fn address(&self, port: u16) -> Option<String> {
        let tailnet_ip = self.tailnet.as_ref().map(|tailnet| tailnet.ip);
        let lan = self.names.lan.iter().find(|ip| Some(IpAddr::V4(**ip)) != tailnet_ip);
        let lan_address = lan.map(|ip| format!("http://{ip}:{port}"));
        let tailnet_address = self.tailnet.as_ref().map(|tailnet| format!("http://{}:{port}", tailnet.host()));
        // A .local name answers only on a home network, so a server whose best address is a public
        // one offers that address.
        let home = lan.is_none_or(|ip| ip.is_private() || ip.is_link_local());
        let local = self.names.local.as_ref().filter(|_| home).map(|name| format!("http://{name}:{port}"));
        let public = self.exposure.public_addresses.first().map(|public| public.origin.clone());
        // A server is reached through its tailnet, at home and away; a computer at home by its .local name.
        let tailnet = self.exposure.server.then(|| tailnet_address.clone()).flatten();
        public.or(tailnet).or(local).or(lan_address).or(tailnet_address)
    }
}

/// The local token, the live cast grants, and where the engine listens.
pub struct Gate {
    state: Mutex<State>,
    reach: watch::Sender<Reach>,
    /// Counts dropped grants, so a connection can end once its access does.
    revocations: watch::Sender<u64>,
    /// The token this user's torrential sends, new each time the engine starts.
    local: Token,
}

impl Gate {
    /// Reached as `exposure` says, and on the network once `accounts` says anyone has one.
    pub fn open(exposure: Exposure, accounts: bool) -> Result<Self, Error> {
        let state = State {
            accounts,
            grants: HashMap::new(),
            misses: Tries::default(),
            names: Names::read(),
            tailnet: Tailnet::read(),
            refused: None,
            exposure,
        };
        let reach = watch::Sender::new(state.reach());
        Ok(Self { state: Mutex::new(state), reach, revocations: watch::Sender::new(0), local: Token::new()? })
    }

    /// The token this user's torrential sends, as 64 hex digits, for the engine to write where only
    /// this user can read it.
    pub fn local_token(&self) -> String {
        self.local.hex()
    }

    /// Whether `token` is the one this user's torrential sends. It compares hashes, so the time it
    /// takes says nothing about the token.
    pub fn is_local(&self, token: &str) -> bool {
        Token::parse(token).is_some_and(|token| token.key() == self.local.key())
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn publish(&self, state: &State) {
        let reach = state.reach();
        self.reach.send_if_modified(|current| std::mem::replace(current, reach) != reach);
    }

    /// Records that the first account exists, so the engine listens on the network from now on.
    pub fn set_up(&self) {
        let mut state = self.state();
        state.accounts = true;
        self.publish(&state);
    }

    /// Where the engine should listen, now and as it changes.
    pub fn reach(&self) -> watch::Receiver<Reach> {
        self.reach.subscribe()
    }

    /// Returns once the engine stops listening on the home network.
    pub async fn closed(&self) {
        let _ = self.reach.subscribe().wait_for(|reach| *reach == Reach::Loopback).await;
    }

    /// Records why the engine could not listen on the home network, or `None` once it could. True
    /// when that differs from what was recorded.
    pub fn refused(&self, why: Option<io::ErrorKind>) -> bool {
        std::mem::replace(&mut self.state().refused, why) != why
    }

    /// Why no phone or TV can reach this machine while it should, in one sentence.
    pub fn unreachable(&self, port: u16) -> Option<String> {
        let state = self.state();
        state.refused.filter(|_| state.reach() == Reach::Network).map(|why| {
            format!(
                "no phone or TV can reach this computer yet, because torrential cannot listen on the home network on port {port} ({why}) and keeps trying"
            )
        })
    }

    /// This machine's .local name, as phones and TVs on the home network open it.
    pub fn local_name(&self) -> Option<String> {
        self.state().names.local.clone()
    }

    pub fn addressing(&self) -> Addressing {
        let state = self.state();
        let tailnet = state.tailnet.as_ref().and_then(|tailnet| tailnet.name.clone());
        Addressing { local: state.names.local.clone(), tailnet, exposure: state.exposure.clone() }
    }

    /// The address another phone or computer opens to sign in, with the engine on `port`.
    pub fn address(&self, port: u16) -> Option<String> {
        self.state().address(port)
    }

    /// Counts a token from `from` that opened nothing.
    pub fn missed(&self, from: IpAddr, now: i64) {
        self.state().misses.count(from, now, MISSES_PER_MINUTE);
    }

    /// Whether `from` offered so many tokens that opened nothing this minute that the engine checks
    /// none from it until the minute ends.
    pub fn spent(&self, from: IpAddr, now: i64) -> bool {
        self.state().misses.spent(from, now, MISSES_PER_MINUTE)
    }

    /// A grant that serves file `index` of download `id` to whoever has its URL, until it is
    /// dropped. `name` gives the URL a file name a TV can show.
    pub fn grant(self: &Arc<Self>, id: TorrentId, index: u32, name: &str) -> Result<CastGrant, Error> {
        self.issue(id, index, name, true)
    }

    /// The same for ffmpeg on this machine, which keeps the engine on 127.0.0.1.
    pub fn lend(self: &Arc<Self>, id: TorrentId, index: u32, name: &str) -> Result<CastGrant, Error> {
        self.issue(id, index, name, false)
    }

    fn issue(self: &Arc<Self>, id: TorrentId, index: u32, name: &str, cast: bool) -> Result<CastGrant, Error> {
        let token = Token::new()?;
        let path = format!("{CAST}{}/{}", token.hex(), super::http::url_name(name));
        let key = token.key();
        let mut state = self.state();
        state.grants.insert(key, Grant { id, index, path: path.clone(), cast });
        self.publish(&state);
        Ok(CastGrant { gate: Arc::downgrade(self), key, token: token.hex(), path })
    }

    /// The file a live grant serves at exactly `path`.
    pub fn granted(&self, path: &str) -> Option<Granted> {
        let token = path.strip_prefix(CAST)?.split('/').next()?;
        let key = Token::parse(token)?.key();
        let state = self.state();
        let grant = state.grants.get(&key).filter(|grant| grant.path == path)?;
        Some(Granted { id: grant.id, index: grant.index, key })
    }

    fn drop_grant(&self, key: Key) {
        let mut state = self.state();
        if state.grants.remove(&key).is_some() {
            self.publish(&state);
            self.revocations.send_modify(|count| *count += 1);
        }
    }

    /// Returns once `granted` is dropped.
    pub async fn dropped(&self, granted: &Granted) {
        let mut revocations = self.revocations.subscribe();
        while self.state().grants.contains_key(&granted.key) {
            if revocations.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Lets whoever has its URL fetch one file, until it is dropped. A TV plays a cast from one, and
/// ffmpeg reads a video through one.
pub struct CastGrant {
    gate: Weak<Gate>,
    key: Key,
    token: String,
    path: String,
}

impl CastGrant {
    /// The path the file is served at, such as `/cast/5f0c…/Sintel.mkv`, to put after the address
    /// the TV reaches this Mac by.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The random part of the path, which no other grant's has.
    pub fn token(&self) -> &str {
        &self.token
    }
}

impl Drop for CastGrant {
    fn drop(&mut self) {
        if let Some(gate) = self.gate.upgrade() {
            gate.drop_grant(self.key);
        }
    }
}

#[cfg(test)]
mod tests;
