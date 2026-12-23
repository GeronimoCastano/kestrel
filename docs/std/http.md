# std.http

HTTP and HTTPS requests, and a server that answers them. The first half of this page is
about sending requests; [`serve`](#a-server) is about answering them. A
[live connection](#live-connections) stays open, for messages in both directions.

Each call returns the status, body and headers of the
reply, or an Error when no usable reply arrives. libcurl does the transfer on
macOS and Linux. WinHTTP does it on Windows. The library loads on the first
request, so a program that never imports `std.http` never loads it.

```kestrel
import std.http

let reply := http.get("https://example.org/data.json")?
print(reply.status)
print(reply.body)
print(http.header(reply, "content-type") ?? "unknown")
```

## Response

```kestrel
public record Response(status : Int, body : String, headers : String = "")
```

`status` is the HTTP status code. `body` is the reply body, which must be UTF-8
text. `headers` holds every response header, one `Name: value` line each, joined
by LF. Read a single header with `header`.

A 404 or a 500 is a normal `Response`. The program decides what to do with it.

## Functions

### `get(url, headers, timeoutMs, maxBytes)`

Sends a GET request.

```kestrel
get(url : String, headers : Map[String, String] = Map(), timeoutMs : Int = 30000, maxBytes : Int = 67108864) : Response or Error with Effects
```

| Argument | Meaning |
|---|---|
| `url` | An `http://` or `https://` address. |
| `headers` | Request headers, as a `Map` from name to value. Default: none. |
| `timeoutMs` | Milliseconds for the whole request, redirects included. Default: 30000. |
| `maxBytes` | The largest body the reply may carry. Default: 64 MiB (67108864 bytes). |

```kestrel
let reply := http.get("https://example.org/", headers = Map("Accept" => "text/html"))?
print(reply.status)
```

### `getBytes(url, headers, timeoutMs, maxBytes)`

Sends a GET request whose reply can be any data, such as an image or an archive. It
takes the arguments of `get` and returns `BytesResponse or Error`.

```kestrel
public record BytesResponse(status : Int, body : Bytes, headers : String = "")
```

```kestrel
import std.fs

let picture := http.getBytes("https://example.org/logo.png")?
if picture.status == 200 {
    fs.writeBytes("logo.png", picture.body)?
}
```

### `post(url, body, contentType, headers, timeoutMs, maxBytes)`

Sends a POST request. The body goes out as UTF-8 text, and `contentType` becomes
its Content-Type. The default is `application/json`. An empty `contentType` sends
no Content-Type header. A `headers` map that also names Content-Type is an Error.

```kestrel
let reply := http.post("https://example.org/api/items", "{\"name\":\"lamp\"}")?
print(reply.status)
```

### `request(method, url, body, headers, timeoutMs, maxBytes)`

Sends a request with any method, such as `PUT`, `DELETE` or `HEAD`. The method is
a token: letters, digits and the punctuation RFC 9110 allows in method names. A
`HEAD` reply has an empty body.

```kestrel
let reply := http.request("DELETE", "https://example.org/items/7")?
print(reply.status)
```

### `header(reply, name) : Option[String]`

Returns the value of the first header named `name`. The name matches without
regard to case, and the value loses its surrounding blanks. Returns `None` when
the reply has no such header. Use `reply.headers` to read every line, such as a
`Set-Cookie` that appears more than once.

```kestrel
print(http.header(reply, "Content-Type") ?? "no type")
```

## Errors

An Error means that the program has no usable reply. The usual causes are:

- The URL does not start with `http://` or `https://`.
- The method is not a token, or `timeoutMs` or `maxBytes` is out of range.
- A header name is not a token, or a header value holds a line break or a control character.
- The same header name appears twice, without regard to case.
- The host does not resolve, the connection is refused, or the TLS check fails.
- The request times out, or its task is cancelled.
- The body is larger than `maxBytes`, or it is not UTF-8 text.
- A redirect loops past 10 hops, points at an address that is not http or https,
  or goes from https to http.

Errors about a transfer name the host. No message shows a header value, or the
user name and password in a URL.

## Redirects

The transfer follows at most 10 redirects. Every hop uses the same headers, except
for those that carry credentials, described below.

- 301 and 302 turn a POST into a GET and drop its body.
- 303 turns any request into a GET and drops its body.
- 307 and 308 keep the method and the body.
- Authorization, Proxy-Authorization and Cookie stop at the first redirect that
  changes the host or port, and they stay withheld for the rest of the redirects.
  Any other header, such as an API key in a header of its own, goes to every hop.
- A redirect from `https://` to `http://` is refused.

## Limits and security

- TLS checks the server certificate and the host name on every HTTPS request.
  No option turns that check off.
- `maxBytes` applies to the body. A `Content-Length` above the limit stops the
  transfer before the body is read. Other bodies stop when they pass the limit.
- `timeoutMs` covers the whole request, including every redirect.
- The client sends no `Accept-Encoding` header and does not decode compressed
  replies. `get` returns an Error for a compressed body, because it is not text, and
  `getBytes` returns the compressed data.
- There is no cookie jar. Client certificates and streamed bodies are not
  supported.
- A response header value that is not UTF-8 is read as Latin-1. On Windows the
  system replaces the bytes that are not UTF-8 with `U+FFFD` first.

## Concurrency

Start several requests with `async` and collect them in a `scope`:

```kestrel
scope {
    let first := async http.get("https://example.org/a")
    let second := async http.get("https://example.org/b")
    print((await first)?.status)
    print((await second)?.status)
}?
```

`cancel` stops a request, and the awaited result is an Error. On macOS and Linux,
a cancel stops a transfer that is still receiving data soon after the cancel. On
Windows, a cancel takes effect between chunks of the body, so a request that is
still waiting for its reply ends when the reply starts or the time runs out.

## Platform notes

On macOS and Linux, the first request loads libcurl. If libcurl is missing, the
Error says why. Install it with the system package manager or Homebrew. On
Windows, the transfer uses WinHTTP, which ships with the operating system.

## A server

`http.serve(port, answer)` listens on `port` and calls `answer` for each request. The
handler takes a `Request` and returns a `Response`, so a test can call it without a network.

```kestrel
import std.http
import std.json

record Order(book : String, copies : Int)

function answer(q : Request) : Response or Error with Effects = match (q.method, q.path) {
    ("GET", "/health") => Response(200, "ok"),
    ("POST", "/orders") => {
        let order : Order := json.decode(q.text()?)?
        Response(201, json.encode(order), "Content-Type: application/json")
    },
    _ => match q.path.split("/") {
        ["", "orders", id] => Response(200, f"order {id}"),
        _ => Response(404, "Not found"),
    },
}

http.serve(8080, answer)?
```

```kestrel
serve(port : Int, answer : Request -> Response or Error with Effects, host : String = "127.0.0.1", processes : Int = 1, workers : Int = 64, maxBytes : Int = 1048576, timeoutMs : Int = 30000) : void or Error with Effects
```

| Argument | Meaning |
|---|---|
| `port` | The port, from 1 to 65535. |
| `answer` | Your handler. It can also return `BytesResponse or Error`, for images and other data. |
| `host` | The address to listen on. The default accepts programs on this computer only. `"0.0.0.0"` accepts every network. |
| `processes` | How many copies of the program serve the port. See [Crashes and copies](#crashes-and-copies). |
| `workers` | How many handlers run at once in each process. A visitor who waits or sends slowly takes none. |
| `maxBytes` | The largest request body. A larger one gets a 413. |
| `timeoutMs` | The time a visitor has to send a whole request, and then to read its reply. |

`serve` returns after a stop signal: Ctrl+C, or the SIGTERM that a host sends before an
update. It takes no new visitors, finishes the requests that have started and returns.

### Request

```kestrel
public record Request(method : String, path : String, query : String = "", headers : String = "", body : Bytes = "".bytes(), address : String = "")
```

| Member | Gives |
|---|---|
| `q.text()` | The body as text, or an Error when it is not UTF-8. |
| `q.param("page")` | `Some("2")` for `/orders?page=2`. |
| `q.form("name")` | A field of a submitted HTML form. |
| `q.header("Authorization")` | A header, without regard to case. |
| `q.cookie("session")` | A cookie. |

`path` stays percent-encoded: `/files/a%2Fb` has two parts, not three. Decode a part with
`encoding.percentDecode`. A `HEAD` request reaches the handler as `GET`, and the visitor
gets the headers without the body. `address` is the proxy's address when a proxy stands in
front.

### Response headers

The last argument holds one `Name: value` line for each header. A reply without a
Content-Type is `text/plain; charset=utf-8`, or `application/octet-stream` for bytes. The
server writes `Content-Length`, `Date` and `Connection` itself.

Put a value that comes from a visitor in with `withHeader`. It returns an Error for a line
break, which would start another header:

```kestrel
Response(303, "").withHeader("Location", next)?
```

### Errors

When the handler returns an Error, the visitor gets a plain 500 and the message goes to
standard error, without the query. Send an expected problem as a `Response`, such as a 404.

A malformed or ambiguous request gets a 400 and never reaches the handler. The server
refuses a head above 32 KiB, more than 100 headers, two `Content-Length` headers, and
`Content-Length` together with `Transfer-Encoding`.

### Crashes and copies

A runtime stop, such as a list index out of range, ends the whole process. With one
process, that ends the server. With `processes = 4`, three keep serving while a new one
replaces the fourth:

```kestrel
http.serve(8080, answer, processes = 4)?
```

Each copy runs the program from its first line, so work above `serve` happens once in each
copy. Copies share no memory: keep sessions and counters in a database. The requests that
were running in the stopped process get no reply. `processes` above 1 needs macOS or Linux.

### Live connections

A request gets one reply. Chat, games and shared documents need a connection that stays open,
where each side sends when it has something to say. `serve` accepts them (as WebSockets, which
every browser and platform speaks) when you give it a second function:

```kestrel
import std.http

function answer(q : Request) : Response or Error with Effects = Response(200, "ok")

function echo(live : Live) : void or Error with Effects {
    for (message in live) {
        live.send("you said " + message)?
    }
}

http.serve(8080, answer, live = echo)?
```

The function gets a task of its own for each connection. The loop ends when the other side
leaves, and the connection closes when the function returns. If it returns an Error, the
message goes to standard error.

`live.request` is the request that opened the connection. Use its path to choose a room, and
its cookies or headers to see who it is. Refuse a visitor with `live.close("Sign in first")`.

Any task can send to any `Live`, so a chat room is a list of them behind a `Mutex`:

```kestrel
function chat(live : Live, room : Mutex[List[Live]]) : void or Error with Effects {
    using all := room.lock()? { all.value = all.value + [live] }
    for (message in live) {
        using all := room.lock()? {
            for (each in all.value) { let _ := each.send(message) }
        }
    }
    using all := room.lock()? {
        all.value = all.value.filter(each => each.id != live.id).toList()
    }
}

let room := Mutex[List[Live]]([])
http.serve(8080, answer, live = live => chat(live, room))?
```

`let _ :=` ignores the Error for someone who has just left.

| Member | Does |
|---|---|
| `live.send(text)`, `live.send(bytes)` | Queues a message and returns at once. An Error means that the connection is closed. |
| `live.receive()` | Waits for a text message. `None` means that the connection has ended. |
| `live.receiveBytes()` | Waits for a message of either kind. |
| `live.close(reason = "")` | Closes the connection after the messages that wait. |
| `live.problem()` | Why the connection ended, or `None` when it closed in the usual way. |

`serve` takes two more arguments with `live`:

| Argument | Meaning |
|---|---|
| `lives` | How many live connections one process holds, 1000 unless you say otherwise and at most 4000. The next visitor gets a 503. |
| `origins` | Other sites whose pages may connect, as `["https://www.example.com"]`. |

A browser sends a visitor's cookies with a connection from any page, so a page from another
site gets a 403 unless `origins` names it. Apps send no origin, and they may connect.

`maxBytes` also limits one message. Someone who reads so slowly that 16 MB of messages wait is
disconnected, so the others in a room never wait for them. The server checks silent connections
every 30 seconds and drops those that no longer answer.

A room lives in one process. With several processes or servers, send each message through a
database or Redis so that every copy hears it.

#### From a program

`http.connect` opens a live connection to a server and gives the same `Live`:

```kestrel
let live := http.connect("wss://example.org/rooms/7", headers = Map("Authorization" => "Bearer " + token))?
live.send("hello")?
for (message in live) { print(message) }
print(live.problem() ?? "closed")
```

It does not reconnect by itself. After a loss, ask the server for what you missed and connect
again. Linux and macOS use libcurl and Windows uses WinHTTP, as for requests.

### On the internet

`serve` speaks plain HTTP/1.1. Put a proxy or a host's load balancer in front for HTTPS, as
with most application servers. Keep `host` at its default when the proxy runs on the same
computer.

One process holds up to 100,000 connections when the system allows that many open files.

To serve more people, run several servers behind the load balancer. Three habits make that
safe:

- Keep what matters in one [database](sql.md), which every copy shares. Let it decide
  contested steps, as in `UPDATE products SET stock = stock - 1 WHERE id = ? AND stock > 0`,
  so two copies never sell the same last item.
- Use [Redis](redis.md) for answers worth keeping for a minute and for messages between
  copies. Treat an Error from it as a missing answer, so the server works without it.
- Answer a path such as `/health`, so the load balancer sends nobody to a copy that is gone.
