//! std.crypto against published keys and vectors, and against what other libraries made.
use kestrel::native::TemporaryDirectory;
use std::process::{Command, Output};

// The keys that RFC 7515 publishes in its appendix A.2 (RSA) and A.3 (P-256), so they protect
// nothing. PyJWT and Python's cryptography made the tokens, the password hash and the box.
/// PKCS #8, as openssl genpkey writes it.
const RSA: &str = concat!(
    "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcwggSjAgEAAoIBAQCh+BYK4uPJtGXOjS1lYmM2K5J9vinh8CR3/BYl",
    "zJChNuOL2TSXxbbqY913EeZ8dCn5VrD7io8ImtxLaYk8wTM/U+3QGbh3hCUv7JFP5IV3aVlL6kKA0ywPVb9ilE8T",
    "A5a8bpvfbr3SvaNnjuygxmj3AbONv/s4yDQs4v5tJ/reSlpIdJed1LnPmt7Ex1sFhSwsD174pcF1A5L5ROjtZMEQ",
    "xrZHYJqkeDrrnGya11UxMFBji4NmXG9veoKjlnAqH2QbgtPr8jkiGUkftoaHLFcW9Qr4NY2ai50Xw0Byj3+H2JoY",
    "2PyrZ62EWQwuz3WTOTY8BwNNb2BvniHgVFbK5emhAgMBAAECggEAEq5xpGnNCivDflJsRQBXHx1hdR1k6Ulwe2JZ",
    "D50LpXyWPEAeP88vLNO97IjlA7/GQ5sLKMgvfTeXZx9SE+7YwVol2NXOoAJe46sui395IW/GO+pWJ1O0BkTGoVEn",
    "2bKVRUCgu+GjBVaYLU6f3l9kJfFNS3E0QbVdxzubSu3Mkqzjkn439X0M/V51gfpRLI9JYanrC4D4qAdGcopV/0ZH",
    "HzQlBjudU2QvXt4ehNYTCBr6XCLQUShb1juUO1ZdiYoFaFQT5Tw8bGUl/x/jTj3ccPDVZFD9pIuhLhBOneufuBiB",
    "4cS98l2SR/RQyGWSeWjnczT0QU91p1DhOVRuOopznQKBgQDgHMQQ60imZV1URk0KpLttoLhyt3SmqdEf/kgHePDd",
    "tzEafpAu+cS191R2JiuoF2yzWXnwFDcqGigp5BNr0AHQfD8/Lk8l1Mk09jxxCfui5nYooNyac8YFjm3vItzVCVDn",
    "Ed3BbVWG8qf6deqElMGAg+C2V0L4oNXnP7LZcPAZRwKBgQC5A8R+CZW2MvRTLLHzwZkUXV866cff7tx6kqa0finG",
    "G0KgeqlaZPxgCZnFp7AeAcCMtiynVlJ7vMVgePsLq6XtON4tB5kP9jAPrq3rbAOal78eUH5OcED6eNuCV8ixEu1e",
    "WcPNCS/l1OW1EnXUEoEHKl54Xrrz2uNwkgMTP1FZ1wKBgAcCn1dwJKufzBWQxWQp1vsM5fggqPN1qGb5y0MAk3g7",
    "/Ls5bkUp5u9SN0Ai3Ya6hNnvWJMb7sXQX6U/zyO2M/hTip7tUeh7CXgwo59dkpN75gJLVds29+DAncu3KXU4f2Fa",
    "+7bLNrur53k8KwPOq2bbuTG69QtV7Jr5MR0AHWKNAoGBAIf/evpitUf+4JYbLpvNXWcY052Mpz22aR84mY3nh3F2",
    "LF2mjMJDpTg7FmuyPcVw6EcGyoAe9fa65iNqCq+jdw6PVNGo2hxfjSiZ8IIzHdsPXI89//pMjZcQK9r+CCoRjaZj",
    "OYiIDktVWZzmevJuv6WywUqd57LE3Zar3dLSIkx1AoGAIYd7DHOhrWvxkwPQsRM2tOgrjbcrfvtQJipd+DlcxyVu",
    "uM9sQLdgjVk2oy26F0EmpScGLq2MowX7fhd/QJQ3ydy5cY7YIBi87w93IKLEdfnbJtoOPLUW0ITrJReOgo1cq9Sb",
    "sxYawBgfp/gh6A5603k2+ZQwVK0JKSHuLFkuQ3U=",
);
/// PKCS #1, as openssl genrsa wrote it for years.
const RSA_OLD: &str = concat!(
    "MIIEowIBAAKCAQEAofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd/wWJcyQoTbji9k0l8W26mPddxHmfHQp+Vaw+4qP",
    "CJrcS2mJPMEzP1Pt0Bm4d4QlL+yRT+SFd2lZS+pCgNMsD1W/YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb/7OMg0",
    "LOL+bSf63kpaSHSXndS5z5rexMdbBYUsLA9e+KXBdQOS+UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qC",
    "o5ZwKh9kG4LT6/I5IhlJH7aGhyxXFvUK+DWNmoudF8NAco9/h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRW",
    "yuXpoQIDAQABAoIBABKucaRpzQorw35SbEUAVx8dYXUdZOlJcHtiWQ+dC6V8ljxAHj/PLyzTveyI5QO/xkObCyjI",
    "L303l2cfUhPu2MFaJdjVzqACXuOrLot/eSFvxjvqVidTtAZExqFRJ9mylUVAoLvhowVWmC1On95fZCXxTUtxNEG1",
    "Xcc7m0rtzJKs45J+N/V9DP1edYH6USyPSWGp6wuA+KgHRnKKVf9GRx80JQY7nVNkL17eHoTWEwga+lwi0FEoW9Y7",
    "lDtWXYmKBWhUE+U8PGxlJf8f40493HDw1WRQ/aSLoS4QTp3rn7gYgeHEvfJdkkf0UMhlknlo53M09EFPdadQ4TlU",
    "bjqKc50CgYEA4BzEEOtIpmVdVEZNCqS7baC4crd0pqnRH/5IB3jw3bcxGn6QLvnEtfdUdiYrqBdss1l58BQ3Khoo",
    "KeQTa9AB0Hw/Py5PJdTJNPY8cQn7ouZ2KKDcmnPGBY5t7yLc1QlQ5xHdwW1VhvKn+nXqhJTBgIPgtldC+KDV5z+y",
    "2XDwGUcCgYEAuQPEfgmVtjL0Uyyx88GZFF1fOunH3+7cepKmtH4pxhtCoHqpWmT8YAmZxaewHgHAjLYsp1ZSe7zF",
    "YHj7C6ul7TjeLQeZD/YwD66t62wDmpe/HlB+TnBA+njbglfIsRLtXlnDzQkv5dTltRJ11BKBBypeeF6689rjcJID",
    "Ez9RWdcCgYAHAp9XcCSrn8wVkMVkKdb7DOX4IKjzdahm+ctDAJN4O/y7OW5FKebvUjdAIt2GuoTZ71iTG+7F0F+l",
    "P88jtjP4U4qe7VHoewl4MKOfXZKTe+YCS1XbNvfgwJ3Ltyl1OH9hWvu2yza7q+d5PCsDzqtm27kxuvULVeya+TEd",
    "AB1ijQKBgQCH/3r6YrVH/uCWGy6bzV1nGNOdjKc9tmkfOJmN54dxdixdpozCQ6U4OxZrsj3FcOhHBsqAHvX2uuYj",
    "agqvo3cOj1TRqNocX40omfCCMx3bD1yPPf/6TI2XECva/ggqEY2mYzmIiA5LVVmc5nrybr+lssFKneeyxN2Wq93S",
    "0iJMdQKBgCGHewxzoa1r8ZMD0LETNrToK423K377UCYqXfg5XMclbrjPbEC3YI1ZNqMtuhdBJqUnBi6tjKMF+34X",
    "f0CUN8ncuXGO2CAYvO8PdyCixHX52ybaDjy1FtCE6yUXjoKNXKvUm7MWGsAYH6f4IegOetN5NvmUMFStCSkh7ixZ",
    "LkN1",
);
const CURVE: &str = concat!(
    "MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgjpsQnnGQmL+YBIffH1136cspYG6+0iY7X1fCE9+E",
    "9LKhRANCAAR/zc4ncPbEXUGDy+5v20t7WAczNXvp7xO6z248e9FURcfxRM0bvZt+hyzf7bnuufSzaV1uqQskrYpG",
    "IyiFiOWt",
);
const N: &str = concat!(
    "ofgWCuLjybRlzo0tZWJjNiuSfb4p4fAkd_wWJcyQoTbji9k0l8W26mPddxHmfHQp-Vaw-4qPCJrcS2mJPMEzP1Pt",
    "0Bm4d4QlL-yRT-SFd2lZS-pCgNMsD1W_YpRPEwOWvG6b32690r2jZ47soMZo9wGzjb_7OMg0LOL-bSf63kpaSHSX",
    "ndS5z5rexMdbBYUsLA9e-KXBdQOS-UTo7WTBEMa2R2CapHg665xsmtdVMTBQY4uDZlxvb3qCo5ZwKh9kG4LT6_I5",
    "IhlJH7aGhyxXFvUK-DWNmoudF8NAco9_h9iaGNj8q2ethFkMLs91kzk2PAcDTW9gb54h4FRWyuXpoQ",
);
const X: &str = "f83OJ3D2xF1Bg8vub9tLe1gHMzV76e8Tus9uPHvRVEU";
const Y: &str = "x_FEzRu9m36HLN_tue659LNpXW6pCyStikYjKIWI5a0";
/// `{"sub":"ada","exp":4102444800,"aud":"shop"}`, signed with each kind of key.
const RS256: &str = concat!(
    "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCIsImtpZCI6ImEifQ.eyJzdWIiOiJhZGEiLCJleHAiOjQxMDI0NDQ4M",
    "DAsImF1ZCI6InNob3AifQ.k9ai8Bg7wYolVkHLkb_2LH_GTD9ozE255o_mPUQjGUkoLzN5Qyv4c5YRIBvtW4Qqm8",
    "AQnstroD4l8Z3ku58REkha5_gjmYUlPvMhzT62PK0s2Nc1E0f0DNJ6iH3EkVTmtExcUNJwcoWzf_CmwepUbskOUh",
    "rBNctBIOOVkrQgjB_pA1ZJB4IQPMQ3V1Qk9QKbGfBrLdjzPEFk7ZWIf_ucgmfbZpJ6AEYJJgxxJ3llzEaBgqCJWF",
    "UyYN7gLke4pd4YADn-waoBpYoeuZO-oon7uIk19y5IpOM8GoTnjRJ6hxwyoIs8n7Je2lKmbmfOH1lN6eio2K_rff",
    "t4LaTjE8Magw",
);
const ES256: &str = concat!(
    "eyJhbGciOiJFUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJhZGEiLCJleHAiOjQxMDI0NDQ4MDAsImF1ZCI6InN",
    "ob3AifQ.v8-zB1QW84EQuUbal2M5ZRe7iFXSZpG091Y0uqjknDP9ZEA-pwwq4Mt6_qmMhXRuk2huMPG_XpKVg71v",
    "xwzILg",
);
const HS256: &str = concat!(
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiJhZGEiLCJleHAiOjQxMDI0NDQ4MDAsImF1ZCI6InN",
    "ob3AifQ.iNurgtEX7CpAxEfORsbpmyUhrSWCJdEUAaNZI-SDQE8",
);
/// The header asks for a check that nobody knows.
const CRITICAL: &str = concat!(
    "eyJhbGciOiJSUzI1NiIsInR5cCI6IkpXVCIsImNyaXQiOlsiZXhwMiJdLCJleHAyIjoxfQ.eyJzdWIiOiJhZGEiL",
    "CJleHAiOjQxMDI0NDQ4MDAsImF1ZCI6InNob3AifQ.dniduzRGWmXujPR6K6z6zt2OUg6wJ8D79f4Au1hyQl8QTz",
    "b97gqgrP_B1cyaMJDPu_4qA2lbvvfB00IMp17TwYdSis8M-dEKzpL9AC0mzhU2IUHX7TfyMsZKnyIFREejOnWbLT",
    "L7Zpgx_eBwXA2LRP_KmOFFeo1L8e6Gl5kH7oWdqlqjx0uvKJ896TPhrekfn7_QyESC10Xq7Rd3mnc79S4MDnKiAA",
    "qBm2pii3sztYggra8kmA_if_FdDK2I-2hHP8d6fuYAFVMFAJPjQ6dI1iH6HhFio6w7uji0y89fQ0JzRVaKr2u0Sx",
    "0Q4UKdMsUknR22i2MDmtNfrgw9LWEB6w",
);
/// XChaCha20-Poly1305 with the key 80..9f and the context "user 7".
const BOX: &str = concat!(
    "AUBBQkNERUZHSElKS0xNTk9QUVJTVFVWV2-goPxcA-W4v5TZenxBlo69bRedPoPUO5V2V5STwOk5VyoXACUr-sy-",
    "0pAsITlsu3McfxsLSqZEC_OoL07afjmuZMZwjFTCFsuWty4SE7RSL4ybpA212UWxG2m5gsG7nj8_rCvDaUiPdrI4",
    "NWXT__kh-WZMl2N9qXaIEvYVxosTtS4",
);

fn pem(kind: &str, body: &str) -> String {
    format!("-----BEGIN {kind}-----\\n{body}\\n-----END {kind}-----\\n")
}

fn run(source: &str) -> Output {
    let directory = TemporaryDirectory::new(&std::env::temp_dir()).unwrap();
    let file = directory.path().join("main.kes");
    let key_set = format!(
        r#"{{"keys":[{{"kty":"OKP","kid":"z","x":"AA"}},{{"kty":"RSA","kid":"a","use":"sig","n":"{N}","e":"AQAB"}},{{"kty":"EC","crv":"P-256","kid":"b","x":"{X}","y":"{Y}"}}]}}"#
    )
    .replace('"', "\\\"");
    let source = format!("import std.crypto\n{source}")
        .replace("KEYSET", &key_set)
        .replace("RSA_NEW", &pem("PRIVATE KEY", RSA))
        .replace("RSA_OLD", &pem("RSA PRIVATE KEY", RSA_OLD))
        .replace("CURVE", &pem("PRIVATE KEY", CURVE))
        .replace("CRITICAL", CRITICAL)
        .replace("RS256", RS256)
        .replace("ES256", ES256)
        .replace("HS256", HS256)
        .replace("BOX", BOX);
    std::fs::write(&file, source).unwrap();
    Command::new(env!("CARGO_BIN_EXE_kestrel"))
        .arg("run")
        .arg(&file)
        .current_dir(directory.path())
        .output()
        .unwrap()
}

fn stdout(source: &str) -> String {
    let output = run(source);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_password_is_kept_as_its_argon2id_hash() {
    let text = stdout(
        r#"
let first := crypto.hashPassword("naïve")?
let second := crypto.hashPassword("naïve")?
print(first.startsWith("$argon2id$v=19$m=19456,t=2,p=1$"))
print(first == second)
print(crypto.checkPassword("naïve", first)?)
print(crypto.checkPassword("naive", first)?)
print(crypto.checkPassword("", crypto.hashPassword("")?)?)
// Another program made this one, with other settings.
let other := "$argon2id$v=19$m=64,t=1,p=2$MDEyMzQ1Njc4OWFiY2RlZg$WCNFR1puAHTCjl8J4Mf1LduarZ5LxqJo"
print(crypto.checkPassword("naïve", other)?)
print(crypto.checkPassword("naïve", other.replace("t=1", "t=2"))?)
"#,
    );
    assert_eq!(text, "true\nfalse\ntrue\nfalse\ntrue\ntrue\nfalse\n");
}

#[test]
fn a_damaged_hash_is_an_error_and_not_a_wrong_password() {
    let text = stdout(
        r#"
for (stored in [
    "",
    "secret",
    "$2b$12$abcdefghijklmnopqrstuv",
    "$argon2i$v=19$m=64,t=1,p=2$MDEyMzQ1Njc4OWFiY2RlZg$MDEyMzQ1Njc4OWFiY2RlZg",
    "$argon2id$v=19$m=64,t=1$MDEyMzQ1Njc4OWFiY2RlZg$MDEyMzQ1Njc4OWFiY2RlZg",
    "$argon2id$v=19$m=64,t=0,p=1$MDEyMzQ1Njc4OWFiY2RlZg$MDEyMzQ1Njc4OWFiY2RlZg",
    "$argon2id$v=19$m=99999999999,t=1,p=1$MDEyMzQ1Njc4OWFiY2RlZg$MDEyMzQ1Njc4OWFiY2RlZg",
    "$argon2id$v=19$m=64,t=1,p=-1$MDEyMzQ1Njc4OWFiY2RlZg$MDEyMzQ1Njc4OWFiY2RlZg",
    "$argon2id$v=19$m=64,t=1,p=1$MDEyMzQ1Njc4OWFiY2RlZg$",
    "$argon2id$v=19$m=64,t=1,p=1$*$MDEyMzQ1Njc4OWFiY2RlZg",
]) {
    match crypto.checkPassword("x", stored) {
        Error(e) => print(e.message()),
        _ => print("wrong"),
    }
}
"#,
    );
    assert_eq!(
        text,
        "std.crypto: the stored password is not an Argon2id hash\n".repeat(10)
    );
}

#[test]
fn encrypted_data_opens_only_with_its_key_and_context() {
    let text = stdout(
        r#"
function show(r : String or Error) : String = match r { Error(e) => e.message(), text => text }
let key := crypto.newKey()
let secret := crypto.encrypt("héllo", key, context = "user 1")?
print(show(crypto.decrypt(secret, key, context = "user 1")))
print(secret == crypto.encrypt("héllo", key, context = "user 1")?)
print(show(crypto.decrypt(secret, key)))
print(show(crypto.decrypt(secret, crypto.newKey(), context = "user 1")))
print(show(crypto.decrypt("AQ", key)))
print(show(crypto.decrypt("not base64!", key)))
print(show(crypto.decrypt(secret, "short")))
// Every single change is noticed.
let data := Bytes([7, 0, 255])?
let box1 := crypto.encrypt(data, key)?
print(f"{box1.length()} {crypto.decrypt(box1, key)? == data}")
let mut opened := 0
for (at in range(box1.length())) {
    let changed := [if i == at then b ^ 1 else b for (i, b) in box1.toList().enumerate()]
    match crypto.decrypt(Bytes(changed)?, key) { Error(_) => {}, _ => { opened += 1 } }
}
print(opened)
print(crypto.decrypt("BOX", "gIGCg4SFhoeIiYqLjI2Oj5CRkpOUlZaXmJmam5ydnp8", context = "user 7")?)
"#,
    );
    let other = "std.crypto: the key or the context is another one, or the data was changed\n";
    let format = "std.crypto: this is not something that encrypt made\n";
    assert_eq!(
        text,
        format!(
            "héllo\nfalse\n{other}{other}{format}{format}std.crypto: the key is not one that newKey made\n44 true\n0\nLadies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.\n"
        )
    );
}

const CLAIMS: &str = r#"
import std.time
record Claims(sub : String, exp : Option[double] = None, aud : Option[String] = None, iss : Option[String] = None, nbf : Option[double] = None)
record Odd(sub : String, a : Option[Int], b : List[Option[Int]], c : Option[Int])
record Many(sub : String, exp : double, aud : List[String])
function show(r : Claims or Error) : String = match r { Error(e) => e.message().replace("std.crypto: the token is refused: ", ""), Claims(s, ..) => "from " + s }
let keys := crypto.keySet("KEYSET")?
"#;

#[test]
fn tokens_of_other_programs_are_checked() {
    let text = stdout(&format!(
        "{CLAIMS}{}",
        r#"
for (token in ["RS256", "ES256", "HS256", "CRITICAL"]) {
    print(show(crypto.checkToken(token, keys, Some("shop"))))
}
let secret := "a secret that both of them know.."
print(show(crypto.checkToken("HS256", secret, Some("shop"))))
print(show(crypto.checkToken("HS256", secret + "x", Some("shop"))))
print(show(crypto.checkToken("RS256", secret, Some("shop"))))
print(show(crypto.checkToken("RS256", keys, Some("bank"))))
print(show(crypto.checkToken("RS256", keys, None, issuer = Some("me"))))
print(show(crypto.checkToken("RS256", keys, None)))
// The claims of one token under the signature of another, and a signature with one change.
let (rs, es) := ("RS256".split("."), "ES256".split("."))
print(show(crypto.checkToken(es[0] + "." + es[1] + "." + rs[2], keys, None)))
print(show(crypto.checkToken(rs[0] + "." + rs[1] + ".", keys, None)))
print(show(crypto.checkToken(es[0] + "." + es[1] + "." + "A" * 86, keys, None)))
print(show(crypto.checkToken(rs[0] + "." + rs[1] + "." + rs[2].replace("a", "b"), keys, None)))
for (text in ["", "a.b.c", "..", "RS256".slice(0, 100)]) {
    print(show(crypto.checkToken(text, keys, None)))
}
"#
    ));
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "from ada",
            "from ada",
            "it is not signed with RS256 or ES256",
            "its header asks for a check that this library does not know",
            "from ada",
            "its signature is wrong",
            "it is not signed with HS256",
            "it is for another app",
            "another issuer signed it",
            "from ada",
            "its signature is wrong",
            "its signature is wrong",
            "its signature is wrong",
            "its signature is wrong",
            "it is not a JSON Web Token",
            "it is not a JSON Web Token",
            "it is not a JSON Web Token",
            "it is not a JSON Web Token",
        ]
    );
}

#[test]
fn signed_tokens_match_those_of_other_programs() {
    let text = stdout(&format!(
        "{CLAIMS}{}",
        r#"
let claims := Claims("ada", exp = Some(4102444800.0), aud = Some("shop"))
let key := crypto.signingKey("RSA_NEW", id = "a")?
let old := crypto.signingKey("RSA_OLD", id = "a")?
print(crypto.signToken(claims, key)? == "RS256")
print(crypto.signToken(claims, old)? == "RS256")
print(crypto.signToken(claims, "a secret that both of them know..")? == "HS256")
// A P-256 signature differs each time.
let curve := crypto.signingKey("some words before\nCURVE")?
let mut good := 0
for (_ in range(40)) {
    if show(crypto.checkToken(crypto.signToken(claims, curve)?, keys, Some("shop"))) == "from ada" {
        good += 1
    }
}
print(good)
let now := time.now()
let secret := "a secret of thirty-two letters.."
function signed(c : Claims) : String or Error with Effects = crypto.signToken(c, secret)
print(show(crypto.checkToken(signed(Claims("a", exp = Some(now - 30.0)))?, secret, None)))
print(show(crypto.checkToken(signed(Claims("a", exp = Some(now - 90.0)))?, secret, None)))
print(show(crypto.checkToken(signed(Claims("a", exp = Some(now + 90.0), nbf = Some(now + 80.0)))?, secret, None)))
print(show(crypto.checkToken(signed(Claims("a"))?, secret, None)))
let many := crypto.signToken(Many("a", now + 90.0, ["x", "shop"]), secret)?
let read : Many or Error := crypto.checkToken(many, secret, Some("shop"))
print(match read { Many(_, _, names) => names.length(), _ => 0 })
// A claim that is None is left out, whatever the others hold.
let odd := crypto.signToken(Odd("a:null,\"}{", None, [Some(1), None], None), secret)?
print(odd.split(".")[1])
match crypto.signToken("text", secret) { Error(e) => print(e.message()), _ => print("wrong") }
let other : Many or Error := crypto.checkToken(many, secret, Some("shops"))
print(match other { Error(_) => "refused", _ => "wrong" })
// Anybody with one token can guess a short secret, or one that is empty.
for (short in ["", "a secret of thirty-one letters."]) {
    match crypto.signToken(claims, short) { Error(e) => print(e.message()), _ => print("wrong") }
    let read : Claims or Error := crypto.checkToken(many, short, None)
    match read { Error(e) => print(e.message()), _ => print("wrong") }
}
"#
    ));
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "true",
            "true",
            "true",
            "40",
            "from a",
            "it is too old",
            "it is not valid yet",
            "it has no end",
            "2",
            "eyJzdWIiOiJhOm51bGwsXCJ9eyIsImIiOlsxLG51bGxdfQ",
            "std.crypto: the claims of a token are a record or a Map",
            "refused",
            "std.crypto: the secret for tokens needs 32 characters or more, as newKey() gives",
            "std.crypto: the secret for tokens needs 32 characters or more, as newKey() gives",
            "std.crypto: the secret for tokens needs 32 characters or more, as newKey() gives",
            "std.crypto: the secret for tokens needs 32 characters or more, as newKey() gives",
        ]
    );
}

#[test]
fn a_key_that_cannot_be_used_is_an_error() {
    let text = stdout(
        r#"
for (text in ["", "-----BEGIN PRIVATE KEY-----\nAAAA", "-----BEGIN PRIVATE KEY-----\n*\n-----END PRIVATE KEY-----", "-----BEGIN PRIVATE KEY-----\nMIIC\n-----END PRIVATE KEY-----", "-----BEGIN EC PRIVATE KEY-----"]) {
    match crypto.signingKey(text) { Error(e) => print(e.message()), _ => print("wrong") }
}
for (text in ["", "{\"keys\":[]}", "{\"keys\":[{\"kty\":\"RSA\",\"n\":\"AQAB\",\"e\":\"AQAB\"}]}", "{\"keys\":[{\"kty\":\"EC\",\"crv\":\"P-384\"}]}"]) {
    match crypto.keySet(text) { Error(e) => print(e.message().slice(0, 40)), _ => print("wrong") }
}
// Every signature fits a key with the exponent 1. The others are even, zero, empty and huge.
for (exponent in ["AQ", "AAE", "Ag", "AA", "", "AQAAAAE"]) {
    match crypto.keySet("KEYSET".replace("AQAB", exponent)) { Error(e) => print(e.message()), _ => print("wrong") }
}
match crypto.signToken(Map("a" => 1), "") { Error(e) => print(e.message().slice(0, 42)), _ => print("wrong") }
"#,
    );
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            "std.crypto: the text has no line -----BEGIN PRIVATE KEY-----",
            "std.crypto: the key file has no end",
            "std.crypto: the key file is damaged",
            "std.crypto: the key file is damaged",
            "std.crypto: the text has no line -----BEGIN PRIVATE KEY-----",
            "std.crypto: this is not a key set: JSON:",
            "std.crypto: the key set has no key for R",
            "std.crypto: an RSA key needs 2048 to 819",
            "std.crypto: the key set has no key for R",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the RSA key has an unsafe exponent",
            "std.crypto: the secret for tokens needs 32",
        ]
    );
}
