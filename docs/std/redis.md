# std.redis

Redis is a fast store in memory that several programs share. A server uses it to remember
answers that are slow to compute, to count requests and to pass messages to its other copies.
hiredis, the client library of the Redis project, does the work, and Kestrel loads it on first
use.

```kestrel
import std.redis

let cache := redis.connect("redis://127.0.0.1:6379")?
cache.set("greeting", "hello", seconds = 60)?
print(cache.get("greeting")? ?? "gone")
print(cache.command(["INCR", "visits"])?.int()?)
```

Redis can lose its latest data in a crash, and it can remove keys when its memory is full. Keep
what must not get lost in a database with [`std.sql`](sql.md). A program that runs as one copy
often needs no Redis: a `Map` behind a `Mutex` is a cache too.

Only a server talks to Redis. An app that you ship would carry the password with it.

## `connect(address, connections, timeoutMs)`

```kestrel
connect(address : String, connections : Int = 10, timeoutMs : Int = 5000) : Redis or Error with Effects
```

| Argument | Meaning |
|---|---|
| `address` | `redis://user:password@host:port/database`. Only the host is required. The port is 6379 and the database 0 unless you give them. |
| `connections` | The most connections that this program opens at once for commands. Default: 10. |
| `timeoutMs` | Milliseconds to wait for a free connection, for a new one and for each reply. Default: 5000. |

`connect` opens one connection right away, so a wrong address or password fails here. Read the
address from the environment to keep the password out of your source. Write `%40` for an `@` in
a password.

`rediss://`, with two s, encrypts the connection. It checks that the server's certificate comes
from an authority that OpenSSL trusts and names the host in the address. For an authority of
your own, put the path of its certificate in `SSL_CERT_FILE`.

Install hiredis 1.0 or newer: `apt install libhiredis-dev` on Debian and Ubuntu,
`brew install hiredis` on macOS. If the library is elsewhere, put its path in `KESTREL_HIREDIS`
and that of its TLS part in `KESTREL_HIREDIS_SSL`. `std.redis` runs on macOS and Linux. On
Windows, `connect` gives an Error.

## Redis

Every task can use the same `Redis` at the same time. Each command borrows a connection and
gives it back.

| Method | Result |
|---|---|
| `get(key)` | `Option[String] or Error`: the text, or `None` when the key is not there or has expired. |
| `set(key, value, seconds = 0)` | Keeps the text. It disappears after `seconds`, or stays when that is 0. |
| `delete(key)` | Whether the key was there. |
| `command(words)` | `Reply or Error`: any other command, one text for each word. |
| `publish(channel, message)` | Sends a message and returns how many received it. |
| `subscribe(channels)` | `Subscription or Error`: the messages of those channels. |
| `close()` | Closes the connections. A command that is running finishes first. |

### `command(words)`

```kestrel
cache.command(["LPUSH", "jobs", address])?
let first := cache.command(["LRANGE", "jobs", "0", "9"])?.list()?
```

The words travel apart, so text from a user never becomes a command. The
[list of commands](https://redis.io/docs/latest/commands/) says what each one takes and
answers. When Redis refuses a command, you get an Error with its message.

Commands that change one connection, such as `SELECT`, `AUTH`, `MULTI` and `SUBSCRIBE`, give an
Error, because the next command may use another connection. The address chooses the database,
and `EVAL` runs several steps as one.

A command that waits, such as `BLPOP`, needs a wait shorter than `timeoutMs`. After a late reply
Redis may have run the command, so send it again only if doing it twice is harmless.

Texts are UTF-8. Store other data as text with `Bytes.toHex()` or `encoding.base64Encode`.

## Reply

| Method | Result |
|---|---|
| `string()` | The text, or the digits of a number. |
| `int()` | The number, also from a text that holds one. |
| `list()` | The replies in a list. |
| `isNull()` | Whether Redis answered nil, as it does for a key that is not there. |

The first three give an Error when the reply is of another kind.

## Remember an answer

```kestrel
function prices(cache : Redis) : String or Error with Effects {
    match cache.get("prices")? {
        Some(known) => { return known },
        None => {},
    }
    let fresh := computePrices()?
    cache.set("prices", fresh, seconds = 300)?
    return fresh
}
```

After a change, `cache.delete("prices")?` makes the next visitor compute the answer again.

## Limit requests

This allows an address 100 requests a minute, counted over all copies of the server:

```kestrel
function allowed(store : Redis, address : String) : Bool or Error with Effects {
    let key := f"requests:{address}"
    let _ := store.command(["SET", key, "0", "EX", "60", "NX"])?
    return store.command(["INCR", key])?.int()? <= 100
}
```

## Messages between servers

`subscribe` gives a `Subscription` on a connection of its own. `receive()` waits for the next
`Message(channel, text)`. It gives an Error when the subscription was closed, the task was
cancelled or the connection was lost. Redis does not keep messages: whoever is not subscribed at
that moment misses them. Save a chat's history in a database.

With several copies of a [live server](http.md), two people in one chat room may be connected to
different copies. This server sends each message through Redis, so every copy hears it:

```kestrel
import std.http
import std.io
import std.process
import std.redis
import std.time

function chat(live : Live, room : Mutex[List[Live]], store : Redis) : void or Error with Effects {
    using all := room.lock()? { all.value = all.value + [live] }
    for (message in live) {
        let _ := store.publish("chat", message)?
    }
    using all := room.lock()? {
        all.value = all.value.filter(each => each.id != live.id).toList()
    }
}

// Gives the messages of every server to the visitors of this one.
function listen(room : Mutex[List[Live]], store : Redis) : void or Error with Effects {
    let news := store.subscribe(["chat"])?
    while true {
        let message := news.receive()?
        using all := room.lock()? {
            for (each in all.value) { let _ := each.send(message.text) }
        }
    }
}

// Starts again when Redis restarts, until the server stops.
function relay(room : Mutex[List[Live]], store : Redis) : void with Effects {
    while !isCancelled() {
        match listen(room, store) {
            Error(e) => if !isCancelled() { io.eprint(f"chat: {e}") },
            _ => {},
        }
        time.sleep(0.5)
    }
}

function answer(q : Request) : Response or Error = Response(404, "Not found")

function start() : void or Error with Effects {
    let port := parseInt(process.env("PORT")? ?? "8080")?
    let store := redis.connect(process.env("REDIS_URL")? ?? "redis://127.0.0.1:6379")?
    let room := Mutex[List[Live]]([])
    scope {
        spawn relay(room, store)
        http.serve(port, answer, live = live => chat(live, room, store))?
        // The server has stopped. Leaving the scope this way cancels the relay.
        return
    }
}
start()?
```

Start it twice with two values of `PORT`, and put a load balancer in front of both.
