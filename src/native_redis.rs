// Calls into redis_runtime.c for std.redis. The Kestrel side in src/redis.kes owns the API and
// the errors a caller sees; this file only crosses the boundary.
impl Emitter<'_> {
    fn redis_rhs(
        &self,
        operation: &str,
        atoms: &[Atom],
        result: Ty,
        at: String,
    ) -> Result<String, String> {
        let args = atoms.iter().map(|atom| self.atom(atom)).collect::<Vec<_>>();
        // The words of a command as C text. `call` reads them as `words_` and `count_`.
        let words = |call: String| -> Result<String, String> {
            let Ty::Record(list) = self.atom_type(&atoms[1]) else {
                return Err("A Redis command needs a list".into());
            };
            Ok(format!(
                "KRecord_{list} given_ = {}; size_t count_ = given_.handle ? given_.handle->length : 0; \
                 KRedisPart *words_ = k_redis_alloc(count_, sizeof *words_); \
                 for (size_t i_ = 0; i_ < count_; ++i_) {{ KString text_ = k_list_{list}_at(given_, (int64_t)i_, {at}); words_[i_] = (KRedisPart){{'t', k_redis_text(text_.data, text_.length), text_.length}}; }} \
                 bool ran_ = {call}; \
                 for (size_t i_ = 0; i_ < count_; ++i_) free(words_[i_].text); \
                 free(words_);",
                args[1]
            ))
        };
        let number = |setup: String| -> Result<String, String> {
            let (id, success, failure, _) = self.fallible_cases(result)?;
            Ok(format!(
                "(({{ int64_t number_; KError error_; {setup} ran_ ? k_aggregate_{id}_{success}(number_) : k_aggregate_{id}_{failure}(error_); }}))"
            ))
        };
        // A reply as (kinds, texts), one letter and one text for each part.
        let reply = |setup: String| -> Result<String, String> {
            let (id, success, failure, payload) = self.fallible_cases(result)?;
            let Some(Ty::Record(tuple)) = payload else {
                return Err("A Redis reply needs a tuple result".into());
            };
            let Ty::Record(texts) = self.program.layouts[tuple].fields[1].ty else {
                return Err("A Redis reply needs a list".into());
            };
            Ok(format!(
                "(({{ KRedisReply reply_ = {{0}}; KError error_; {setup} \
                 char *letters_ = k_redis_alloc(reply_.count, 1); KRecord_{texts} texts_ = {{0}}; \
                 for (size_t i_ = 0; i_ < reply_.count; ++i_) {{ letters_[i_] = reply_.parts[i_].kind; k_list_{texts}_append(&texts_, k_string_bytes(reply_.parts[i_].text, reply_.parts[i_].length)); }} \
                 KString kinds_ = k_string_bytes(letters_, reply_.count); free(letters_); k_redis_reply_clear(&reply_); \
                 ran_ ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(kinds_, texts_)) : k_aggregate_{id}_{failure}(error_); }}))"
            ))
        };
        match operation {
            "open" => number(format!(
                "bool ran_ = k_redis_open({}, &number_, &error_);",
                args.join(", ")
            )),
            "subscribe" => number(words(format!(
                "k_redis_subscribe({}, words_, count_, &number_, &error_)",
                args[0]
            ))?),
            "run" => reply(words(format!(
                "k_redis_run({}, words_, count_, &reply_, &error_)",
                args[0]
            ))?),
            "receive" => reply(format!(
                "bool ran_ = k_redis_receive({}, &reply_, &error_);",
                args[0]
            )),
            "close" => Ok(format!("k_redis_close({})", args[0])),
            "unsubscribe" => Ok(format!("k_redis_unsubscribe({})", args[0])),
            _ => Err(format!("Unsupported Redis operation {operation}")),
        }
    }
}
