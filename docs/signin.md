# Sign-in

People sign in with a company that already knows them, such as Apple, Google or GitHub, or with
an account of your own server. Your server learns who the person is and gives the app a session,
a long random text that stands for "this is Ada".

[`examples/signin`](https://github.com/GeronimoCastano/kestrel/tree/main/examples/signin) is
the server. `tests/signin_example.rs` runs it against pretend companies and a pretend device, without an
account.
In a Kestrel UI app, `kui.signin` is the other half.

## Your own accounts

`/signin/passkey` shows a page of your server, in the browser that the person uses anyway. The
browser and the system do what people know from other sites:

- They offer a saved passkey or password, and ask for Touch ID, Face ID, Windows Hello or the
  device's code.
- They can use a passkey that is on a phone nearby. The browser shows a code to scan.
- They suggest a strong password for a new account, and save it.

Somebody who signs in with a password is asked once whether to make a passkey. The page needs no
entry in an app store and no developer account. While you develop, it works at
`http://localhost:8080`. For everyone else it needs your domain with HTTPS, because a passkey
belongs to one domain: if you change the domain, the passkeys stop working.

The example does not check the email address, so the app gets an empty one. It also cannot help a
person who loses both the passkey and the password. Both need a service that sends email, and a
link that works once.

Set `OWN_ACCOUNTS=no` to offer companies only.

## Which companies to offer

| App | A good start |
|---|---|
| Any app on an Apple device | Apple, with whichever others you want |
| An app for everyone | Google and Apple |
| A tool for programmers | GitHub |
| A tool for one school or business | Its own company, through `openId` |

Apple's store has a rule about this. An app that offers sign-in with Google, GitHub or a
similar service must also offer one that shares only a name and an email address and lets
people hide the address. Sign in with Apple does that. The store also wants people to be able
to delete their account inside the app. Read
[rules 4.8 and 5.1.1](https://developer.apple.com/app-store/review/guidelines/) before you
submit.

## What happens

1. The app opens `/signin/google` on your server, in the browser.
2. The server sends the browser to Google's page.
3. Google sends the browser back to the server with a code. The server trades the code for the
   person's name, in a request of its own.
4. The server sends the browser back to the app with a code that works once, for a minute.
5. The app trades that code for a session at `/signin/finish`.

## Rules that the example keeps

- **Secrets stay on the server.** The app has none.
- **The code goes back to your app only.** The server accepts the app's link scheme and a port
  of the same computer, and refuses any other address.
- **A caught code is useless.** Another app could receive the link. The app that started the
  sign-in has a second text, the verifier, and `/signin/finish` asks for it. The browser sees
  only the SHA-256 of the verifier.
- **Each link works once.**
- **The identity token is checked**: who made it, for which app, for which visit, and until
  when. The server gets it straight from the company over HTTPS, so
  [the standard](https://openid.net/specs/openid-connect-core-1_0.html#IDTokenValidation) lets
  it skip the signature. A token that comes from anywhere else needs its signature checked,
  and the example does not do that.
- **The database holds no session.** It holds its SHA-256, which signs nobody in.
- **The database holds no password.** It holds an Argon2id hash. After ten wrong passwords an
  address waits a quarter of an hour, and a passkey still works.
- **A wrong password and an unknown address look alike**, in the text and in the time they take.
- **Accounts are not joined by email address.** If two companies report one address, the
  example makes two accounts. Joining them would let one company open the other's accounts.

## Use it in your server

Copy `company.kes`, `accounts.kes`, `own.kes` and `page.kes` beside your own files. `who` tells a route who is asking:

```kestrel
function notes(accounts : Accounts, q : Request) : Response or Error with Effects {
    let account := match who(accounts.db, q)? {
        Some(account) => account,
        None => return Response(401, "Sign in first"),
    }
    return Response(200, f"Notes of {account.name}")
}
```

| Request | Answer |
|---|---|
| `GET /signin/COMPANY` | Sends the browser to the company |
| `GET /signin/passkey` | The page for your own accounts |
| `GET` or `POST /signin/back` | Where the company sends the browser back |
| `POST /signin/finish` | `{"session", "name", "email"}` for a code and its verifier |
| `GET /me` | `{"id", "name", "email"}`, or 401 |
| `POST /signout` | Ends this session |
| `DELETE /me` | Removes the account and all of its sessions |

The app sends `Authorization: Bearer SESSION` with each of the last three.

## Register your app

Each company gives you an id and a secret. Tell it that the return address is
`https://YOUR-SERVER/signin/back`. Then start the server with the companies you want:

```sh
cd examples/signin
export SIGNIN_HOME="https://shop.example"   # your server's public address
export APP_SCHEME="com.example.shop"        # the phone app's link scheme
export GOOGLE_ID="..." GOOGLE_SECRET="..."
export GITHUB_ID="..." GITHUB_SECRET="..."
export APPLE_ID="..." APPLE_SECRET="..."
kestrel run main.kes
```

- **Google** and **GitHub** accept `http://localhost:8080/signin/back` while you develop.
- **Apple** needs a paid developer account, a Services ID as `APPLE_ID` and an HTTPS address.
  It gives you a key file instead of a secret. This prints the secret, which lasts 180 days:

```sh
kestrel run apple_secret.kes AuthKey_ABC123.p8 ABC123 TEAMID com.example.web
```

- **Another company** that follows OpenID Connect needs `OPENID_ISSUER`, `OPENID_ID` and
  `OPENID_SECRET`. The issuer is the address that its documentation names, without a slash at
  the end.

Try each company once with a real account before you release. The tests use pretend ones.
