// Calls into http_runtime.c for one HTTP request. The Kestrel side in src/http.kes
// owns the arguments, the headers, the Response record and the errors a caller
// sees; this file only crosses the boundary with the transfer.
impl Emitter<'_> {
    fn http_rhs(&self, operation: &str, atoms: &[Atom], result: Ty) -> Result<String, String> {
        let args = atoms.iter().map(|atom| self.atom(atom)).collect::<Vec<_>>();
        match operation {
            // request(method, url, body, headers, timeoutMs, maxBytes) : (status, body, headers) or Error
            // requestBytes gives the body as Bytes, which share String's native form.
            // upload takes the request's body as Bytes, and uploadBytes does both.
            "request" | "requestBytes" | "upload" | "uploadBytes" if args.len() == 6 => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("An HTTP request needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ int64_t status_; KString text_; KString headers_; KError error_; k_http_request({}, {}, {}, {}, {}, {}, {}, &status_, &text_, &headers_, &error_) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(status_, text_, headers_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    !matches!(operation, "requestBytes" | "uploadBytes"),
                    args[0],
                    args[1], args[2], args[3], args[4], args[5]
                ))
            }
            // start(method, url, body, headers, timeoutMs) : (reply, status, headers) or Error
            "start" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("An open HTTP reply needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ int64_t reply_, status_; KString headers_; KError error_; k_http_start({}, &reply_, &status_, &headers_, &error_) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(reply_, status_, headers_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            // read(reply) : Bytes or Error
            "read" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                Ok(format!(
                    "(({{ KString part_; KError error_; k_http_read({}, &part_, &error_) ? k_aggregate_{id}_{success}(part_) : k_aggregate_{id}_{failure}(error_); }}))",
                    args[0]
                ))
            }
            // readLine(reply, maxBytes) : (whether a line came, the line) or Error
            "readLine" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("A line of an HTTP reply needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ bool came_; KString line_; KError error_; k_http_read_line({}, &came_, &line_, &error_) ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(came_, line_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            "finish" => Ok(format!("k_http_finish({})", args[0])),
            // stream(connection, status, headers) and streamSend(connection, text) : Bool or Error
            "stream" | "streamSend" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                let call = if operation == "stream" { "k_http_stream" } else { "k_http_stream_send" };
                Ok(format!(
                    "(({{ KError error_; {call}({}, &error_) ? k_aggregate_{id}_{success}(true) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            "streamEnd" => Ok(format!("k_http_stream_end({})", args.join(", "))),
            "collect" => Ok("k_http_collect()".into()),
            "collected" => Ok(format!("k_http_collected({})", args[0])),
            "streamLeft" => Ok(format!("k_http_stream_left({})", args[0])),
            // listen(host, port, maxBytes, timeoutMs) : Int or Error
            "listen" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                Ok(format!(
                    "(({{ int64_t server_; KError error_; k_http_listen({}, &server_, &error_) ? k_aggregate_{id}_{success}(server_) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            // supervise(host, port, processes, timeoutMs) : Bool or Error
            "supervise" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                Ok(format!(
                    "(({{ KError error_; k_http_supervise({}, &error_) ? k_aggregate_{id}_{success}(true) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            // next(server) : (connection, method, target, headers, body, address)
            "next" => {
                let Ty::Record(tuple) = result else {
                    return Err("An HTTP server's request needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ KString method_, target_, headers_, body_, address_; int64_t connection_ = k_http_next({}, &method_, &target_, &headers_, &body_, &address_); k_aggregate_{tuple}_tuple(connection_, method_, target_, headers_, body_, address_); }}))",
                    args[0]
                ))
            }
            "reply" | "replyBytes" => Ok(format!(
                "k_http_reply({}, {})",
                args.join(", "),
                operation == "reply"
            )),
            // connect(url, headers, timeoutMs, maxBytes) : Int or Error
            "connect" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                Ok(format!(
                    "(({{ int64_t live_; KError error_; k_live_connect({}, &live_, &error_) ? k_aggregate_{id}_{success}(live_) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", ")
                ))
            }
            // send(live, message) : Bool or Error
            "send" | "sendBytes" => {
                let (id, success, failure, _) = self.fallible_cases(result)?;
                Ok(format!(
                    "(({{ KError error_; k_live_send({}, {}, &error_) ? k_aggregate_{id}_{success}(true) : k_aggregate_{id}_{failure}(error_); }}))",
                    args.join(", "),
                    operation == "send"
                ))
            }
            // receive(live) : (whether a message came, the message)
            "receive" | "receiveBytes" => {
                let Ty::Record(tuple) = result else {
                    return Err("A live connection's message needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ KString message_; bool came_ = k_live_receive({}, {}, &message_); k_aggregate_{tuple}_tuple(came_, message_); }}))",
                    args[0],
                    operation == "receive"
                ))
            }
            // nextLive(server) : (live, target, headers, address)
            "nextLive" => {
                let Ty::Record(tuple) = result else {
                    return Err("A live connection needs a tuple result".into());
                };
                Ok(format!(
                    "(({{ KString target_, headers_, address_; int64_t live_ = k_http_next_live({}, &target_, &headers_, &address_); k_aggregate_{tuple}_tuple(live_, target_, headers_, address_); }}))",
                    args[0]
                ))
            }
            "allowLive" => Ok(format!("k_http_allow_live({})", args.join(", "))),
            "needLive" => Ok(format!("k_http_need_live({})", args[0])),
            "leave" => Ok(format!("k_http_leave({})", args.join(", "))),
            "problem" => Ok(format!("k_live_problem({})", args[0])),
            "closeLive" => Ok(format!("k_live_close({})", args.join(", "))),
            "isCopy" => Ok(format!("k_http_is_copy({})", args[0])),
            "run" => Ok(format!("k_http_run({})", args[0])),
            "close" => Ok(format!("k_http_close({})", args[0])),
            _ => Err(format!("Unsupported HTTP operation {operation}")),
        }
    }
}
