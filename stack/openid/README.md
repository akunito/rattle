# openid

Sign in with any OpenID Connect provider, from the button to a checked ID token (OpenID Connect Core 1.0, the authorization code flow with PKCE). Tracking: [#1408](https://github.com/openrattleorg/rattle/issues/1408). The checks are [`auth`](../auth/README.md)'s; this crate makes the requests over https with [`client`](../client/README.md), keeps what a sign-in needs until the person comes back, and ties it to their browser.

```rust
let sign_in = openid::SignIn::connect(app, roots, now)?;  // once, at start: reads the provider's document and keys

// GET /sign-in
let answer = sign_in.start(call.request, now)?;           // a 302 to the provider, with a cookie

// GET /sign-in/back, the redirect address registered at the provider
let person = sign_in.finish(call.request, now)?;
let account = (person.id.issuer(), person.id.subject());  // now start the app's own session

let profile = sign_in.profile(&person)?;                  // name, email, email_verified: each may be None
let token = sign_in.renew(&stored_refresh_token)?;        // later, without the person; store token.refresh_token
sign_in.revoke(&stored_refresh_token)?;                   // at sign-out: the provider forgets the token
```

`app` is an `App`: the issuer's address, the client id, the secret (or `None`), the redirect address and the scope. `roots` are the certificates to trust, `now` is the time in seconds since 1970.

## What it keeps

- **Only https, only to who it should be.** The provider's certificate has to lead to `roots`. An answer that redirects is an error, never followed.
- **Each sign-in is used once.** The verifier, the state and the nonce come from the OS random source, stay on the server, and are forgotten the moment that browser comes back with the state, whether or not the sign-in works.
- **Only the browser that started can finish.** A link that carries somebody else's code and state does nothing. The cookie, `__Host-openid`, holds a random name for the browser and no secret of the sign-in.
- **It cannot be filled up.** A sign-in waits ten minutes at most, and 10,000 wait at most; past that the oldest is dropped.
- **A new key of the provider just works.** When a token names an unknown key, the keys are fetched again once, and not more often than once a minute. Keys older than a day are fetched again before they are used.
- **A profile is the person's own.** An answer about another subject is refused. `email_verified` is the word of whoever named that address.
- **The refresh token to use next is always there.** A renewal gives the new one, or the old one when none came.
- **No secret is shown.** The client secret, the code and the tokens are in no error and in no `Debug`, and neither is a profile.

## What it is not

- **Not the app's session.** After `finish`, start your own with [`session`](../session/README.md), under a new id.
- **Not a store for tokens.** Keep the refresh token yourself, and renew once at a time for each person: a provider that sees an old one again may end them all.
- **One server's memory.** The sign-ins that wait are kept in memory: with several servers, send a browser back to the one it started at. A restart ends the sign-ins that were under way; the person tries again.
- **Not a way to reach an account by e-mail address.** Find it by issuer and subject together. An address can change hands.
- **Tested, not proved, and with no outside review.** `stack/test.sh openid` runs whole sign-ins against a provider on loopback that speaks TLS and checks what it is sent. No real provider has been tried yet. `stack/controls.py openid` plants a bug in each guard and requires that its test fails.
