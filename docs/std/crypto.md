# std.crypto

Passwords, encryption, signed tokens and passkeys. You choose what to protect, and the
module chooses the algorithm, the settings and the random numbers. Everything it
writes is a standard format that other languages read.

```kestrel
import std.crypto

let stored := crypto.hashPassword("correct horse")?
print(crypto.checkPassword("correct horse", stored)?)   // true
print(crypto.checkPassword("wrong horse", stored)?)     // false
```

| You want to | Use |
|---|---|
| Keep a user's password | `hashPassword` and `checkPassword` |
| Store something that only your program can read | `newKey`, `encrypt` and `decrypt` |
| Check who signed in with Apple, Google or another service | `keySet` and `checkToken` |
| Give a visitor a pass that your own server checks later | `signToken` and `checkToken` with a secret |
| Call a service that asks for a signed token | `signingKey` and `signToken` |
| Sign people in with a fingerprint or a face | `passkeyChallenge`, `newPasskey` and `checkPasskey` |

For a checksum or an HMAC, see [std.encoding](encoding.md). For random bytes, see
`secureBytes` in [std.random](random.md).

## Passwords

### `hashPassword(password : String) : String or Error`

The text to store instead of the password. It holds an Argon2id hash with its
own random salt, so two users with the same password get different texts. It
needs `with Effects`.

| Argument | Meaning |
|---|---|
| `password : String` | The password as the user typed it. |

One call takes a few hundredths of a second and 19 MB of memory on purpose:
somebody who steals your database can then try only a few guesses at a time.
These are the settings that OWASP recommends. In a server, do this work inside
the request's own task, as `http.serve` already does.

### `checkPassword(password : String, stored : String) : Bool or Error`

Whether `password` is the one that `stored` came from.

| Argument | Meaning |
|---|---|
| `password : String` | The password to test. |
| `stored : String` | A text that `hashPassword` made, or an Argon2id hash from another program. |

An Error means that `stored` is not an Argon2id hash. A wrong password is
`false`, never an Error.

```kestrel
import std.crypto

function signIn(password : String, stored : Option[String]) : Bool or Error {
    // Do the same work for an unknown name, so the time does not tell who has an account.
    let hash := stored ?? "$argon2id$v=19$m=19456,t=2,p=1$bm8gc3VjaCB1c2Vy$Tm9ib2R5IGhhcyB0aGlzIHBhc3N3b3JkIGF0IGFsbCE"
    return crypto.checkPassword(password, hash)? && stored.isSome()
}
```

## Encryption

### `newKey() : String`

A new random key, as text. It needs `with Effects`. Keep the key where you keep
passwords, such as an environment variable of the server or the system's secret
store. Never write it in the source.

### `encrypt(text : String, key : String, context : String = "") : String or Error`

The text in a form that only the key opens. It needs `with Effects`, because
each call uses new random bytes: the same text gives another result each time.

| Argument | Meaning |
|---|---|
| `text : String` | What to protect. With `Bytes` here, the result is `Bytes` too. |
| `key : String` | A key from `newKey`. |
| `context : String` | What the data is for, such as the user's id. It is not secret. |

Nobody without the key can read the data or change it unnoticed. Its length stays
visible.

`decrypt` needs the same `context`. Use it when somebody could move one encrypted
value to another place, such as one user's row to another's: the value does not
open there.

### `decrypt(text : String, key : String, context : String = "") : String or Error`

The text that `encrypt` protected. It is an Error when the key or the context is
another one, or when a single bit was changed.

```kestrel
import std.crypto

let key := crypto.newKey()
let secret := crypto.encrypt("meet at noon", key, context = "user 7")?
print(crypto.decrypt(secret, key, context = "user 7")?)   // meet at noon
```

The format is XChaCha20-Poly1305. The first byte is 1, then come 24 random bytes,
the 16-byte tag and the data. Text is that in Base64 for URLs.

## Tokens

A JSON Web Token is a short text with some claims and a signature: "this is user
7, until 3 o'clock". Anybody can read it, so put no secrets in it. Only the owner
of the key can write it.

### `checkToken(token : String, keys : KeySet, audience : Option[String], issuer : Option[String] = None) : T or Error`

The claims of a token, after every check. `T` is a record with the claims you
want, and other claims are ignored. It needs `with Effects`, because it reads the
clock.

| Argument | Meaning |
|---|---|
| `token : String` | The token. |
| `keys : KeySet` | The public keys of the service that signs, from `keySet`. |
| `audience : Option[String]` | Your app's id at that service. The token must be for it. |
| `issuer : Option[String]` | The service's address, as its tokens have it in `iss`. |

```kestrel
import std.crypto
import std.http

record Visitor(sub : String, email : String = "")

function whoIs(token : String) : Visitor or Error with Effects {
    let reply := http.get("https://www.googleapis.com/oauth2/v3/certs")?
    let keys := crypto.keySet(reply.body)?
    return crypto.checkToken(
        token,
        keys,
        Some("your-app-id.apps.googleusercontent.com"),
        issuer = Some("https://accounts.google.com"),
    )
}
```

Fetch the keys once and keep them for some hours. When a token is refused with
"no key has its id", fetch them again, because services change their keys.

It refuses a token that

- another key signed, or whose text was changed,
- names no algorithm or another one than the key's own,
- has no end (`exp`), is too old or is not valid yet, with 60 seconds of tolerance
  for clocks that are a little wrong,
- is for another app or comes from another issuer,
- asks for a check that this module does not know (`crit`).

Give `None` for the audience only when the service writes none. Without this check,
a token that the user gave to another app would open yours.

### `checkToken(token : String, secret : String, audience : Option[String], issuer : Option[String] = None) : T or Error`

The same for a token that was signed with a secret (HS256).

### `keySet(text : String) : KeySet or Error`

The public keys in a JSON Web Key Set. A sign-in service publishes this page and
names it as `jwks_uri` in its configuration. RSA keys and keys of the curve P-256
are used, and other kinds are left out.

### `signToken(claims : T, secret : String) : String or Error`

A token that your own server can check later with the same secret. The claims are
a record or a Map, and a claim that is `None` is left out. Give it an end with
`exp`, in seconds since 1970, because `checkToken` refuses a token without one.

| Argument | Meaning |
|---|---|
| `claims : T` | A record or a Map with a JSON form. |
| `secret : String` | 32 characters or more and random, such as the result of `newKey`. A shorter one is an Error. |

```kestrel
import std.crypto
import std.time

record Pass(sub : String, exp : double)

let secret := crypto.newKey()
let pass := crypto.signToken(Pass("user 7", time.now() + 3600.0), secret)?
let read : Pass or Error := crypto.checkToken(pass, secret, None)
```

### `signToken(claims : T, key : SigningKey) : String or Error`

A token signed with a private key, for services that know your public key. It
needs `with Effects`. An RSA key signs with RS256 and a P-256 key with ES256.

### `signingKey(pem : String, id : String = "") : SigningKey or Error`

Reads a private key from the text of a PEM file.

| Argument | Meaning |
|---|---|
| `pem : String` | The file's text, with the line `-----BEGIN PRIVATE KEY-----` or `-----BEGIN RSA PRIVATE KEY-----`. |
| `id : String` | The key's name, when the service gave it one. It goes into the token as `kid`. |

Apple's push notifications take such a token. The `.p8` file from your developer
account is the PEM file, and `id` is the key's ten letters:

```kestrel
import std.crypto
import std.datetime
import std.fs

record Sender(iss : String, iat : Int)

function appleToken(team : String, keyId : String) : String or Error with Effects {
    let key := crypto.signingKey(fs.readFile("AuthKey.p8")?, id = keyId)?
    return crypto.signToken(Sender(team, datetime.toUnix(datetime.now())), key)
}
```

## Passkeys

A passkey signs a person in with a fingerprint, a face or the code of a device. The device keeps
the secret half, and your server stores the public half, which is worth nothing to a thief. These
functions do the server's part. The browser does the rest, and
[Sign-in](../signin.md) has a page and a server that you can copy.

```kestrel
import std.crypto

const HOME : String = "https://shop.example"

// The browser made a passkey for the challenge that this visit got.
function join(reply : String, challenge : String) : Passkey or Error =
    crypto.newPasskey(reply, challenge, HOME)

// Later: `known` comes from your database, where `crypto.passkeyId(reply)?` finds it.
function enter(reply : String, challenge : String, known : Passkey) : Passkey or Error with Effects =
    crypto.checkPasskey(reply, known, challenge, HOME)
```

### `passkeyChallenge() : String`

A new random challenge for one visit. It needs `with Effects`. Send it to the browser, keep it on
the server, and accept it once.

### `newPasskey(reply : String, challenge : String, home : String, verified : Bool = true) : Passkey or Error`

Reads the answer of `navigator.credentials.create` and gives what to store: the record
`Passkey(id : String, key : String, uses : Int)`.
Refuse an `id` that your database has already, so nobody takes over another person's passkey.

| Argument | Meaning |
|---|---|
| `reply : String` | The text of `JSON.stringify(credential.toJSON())` in the browser. |
| `challenge : String` | The challenge that this visit got. |
| `home : String` | The site's address, such as `https://shop.example`. `http://localhost:8080` works while you develop. |
| `verified : Bool` | Whether the device must have checked the person. Give `false` only when the passkey comes on top of a password. |

### `checkPasskey(reply : String, key : Passkey, challenge : String, home : String, verified : Bool = true) : Passkey or Error`

Checks the answer of `navigator.credentials.get`. It needs `with Effects`. The result is the
passkey with its new count: store it in place of the old one. An Error means that the person is
not signed in, and its text says why, for your log.

### `passkeyId(reply : String) : String or Error`

The passkey's `id`, to find it in your database. It proves nothing until `checkPasskey` accepts
the reply.

The checks are those of the W3C's
[Web Authentication](https://www.w3.org/TR/webauthn-3/#sctn-rp-operations), and the tests use its
own examples. Keys are ES256 or RS256, which Apple, Google and Microsoft use. The module does
not read attestation, a proof of which company made the device.

## Platforms

Passwords, encryption and tokens with a secret work everywhere. Signatures with
RSA and P-256 keys use the system's own library: Security on macOS and iOS, CNG
on Windows and OpenSSL's `libcrypto` on Linux. On Android, and on a Linux system
without OpenSSL, `checkToken` with a `KeySet` and `signToken` with a `SigningKey`
return an Error, and so does `checkPasskey`. Check them on your server.

## Who wrote the cryptography

Kestrel has no cipher, hash or signature code of its own. Each part comes from a
library that other projects use too:

| Part | Comes from |
|---|---|
| Argon2id and XChaCha20-Poly1305 | [Monocypher](https://monocypher.org) 4.0.3. Cure53 [audited](https://monocypher.org/quality-assurance/audit) version 3 of the library in 2020. |
| SHA-256 and HMAC, for tokens with a secret | [HACL*](https://github.com/hacl-star/hacl-star), which is proved correct |
| RSA and P-256 signatures | The operating system |
| Random bytes | The operating system |

Kestrel's part is the formats around them: it reads the token, the key file and the
stored password, and checks who signed a token or a passkey, for whom and until when. Nobody
outside the project has reviewed that part. Get a security review before you use it
for money or health data.
