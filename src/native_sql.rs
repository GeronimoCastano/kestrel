// Calls into sql_runtime.c for std.sql. The Kestrel side in src/sql.kes owns the API and
// the errors a caller sees; this file only crosses the boundary.
impl Emitter<'_> {
    fn sql_rhs(
        &self,
        operation: &str,
        atoms: &[Atom],
        result: Ty,
        at: String,
    ) -> Result<String, String> {
        let args = atoms.iter().map(|atom| self.atom(atom)).collect::<Vec<_>>();
        let number = |call: String| -> Result<String, String> {
            let (id, success, failure, _) = self.fallible_cases(result)?;
            Ok(format!(
                "(({{ int64_t number_; KError error_; {call} ? k_aggregate_{id}_{success}(number_) : k_aggregate_{id}_{failure}(error_); }}))"
            ))
        };
        match operation {
            "open" => number(format!(
                "k_sql_open({}, {}, {}, {}, &number_, &error_)",
                args[0], args[1], args[2], args[3]
            )),
            "pin" => number(format!("k_sql_pin({}, &number_, &error_)", args[0])),
            "close" => Ok(format!("k_sql_close({})", args[0])),
            "unpin" => Ok(format!("k_sql_unpin({}, {})", args[0], args[1])),
            // run(database, ticket, sql, kinds, values) : (changed, names, cells) or Error
            "run" => {
                let (id, success, failure, payload) = self.fallible_cases(result)?;
                let Some(Ty::Record(tuple)) = payload else {
                    return Err("A SQL call needs a tuple result".into());
                };
                let list = |position: usize| -> Result<(usize, Ty), String> {
                    if let Ty::Record(list) = self.program.layouts[tuple].fields[position].ty
                        && let LayoutKind::List(item) = self.program.layouts[list].kind
                    {
                        return Ok((list, item));
                    }
                    Err("A SQL result needs lists".into())
                };
                let ((names, _), (cells, option)) = (list(1)?, list(2)?);
                let Ty::Record(option) = option else {
                    return Err("A SQL cell needs an Option".into());
                };
                let cases = self.program.layouts[option]
                    .kind
                    .cases()
                    .ok_or("A SQL cell needs an Option")?;
                let case = |name: &str| {
                    cases
                        .iter()
                        .position(|case| case.name == name)
                        .ok_or("A SQL cell needs an Option")
                };
                let (some, none) = (case("Some")?, case("None")?);
                let text = "k_string_bytes(cell_.data, cell_.length)";
                Ok(format!(
                    "(({{ KRecord_{names} given_ = {values}; KString kinds_ = {kinds}; size_t count_ = given_.handle ? given_.handle->length : 0; \
                     KSqlValue *values_ = k_sql_alloc(count_, sizeof *values_); \
                     for (size_t i_ = 0; i_ < count_; ++i_) {{ KString text_ = k_list_{names}_at(given_, (int64_t)i_, {at}); KSqlCell copy_ = k_sql_cell(text_.data, text_.length); values_[i_] = (KSqlValue){{kinds_.data[i_], copy_.data, copy_.length}}; }} \
                     KSqlResult result_ = {{0}}; KError error_; \
                     bool ran_ = k_sql_run({database}, {ticket}, {sql}, values_, count_, &result_, &error_); \
                     for (size_t i_ = 0; i_ < count_; ++i_) free(values_[i_].text); \
                     free(values_); \
                     KRecord_{names} names_ = {{0}}; KRecord_{cells} cells_ = {{0}}; int64_t changed_ = result_.changed; \
                     for (size_t i_ = 0; i_ < result_.columns; ++i_) {{ KSqlCell cell_ = result_.names[i_]; k_list_{names}_append(&names_, {text}); }} \
                     for (size_t i_ = 0; i_ < result_.cells; ++i_) {{ KSqlCell cell_ = result_.items[i_]; k_list_{cells}_append(&cells_, cell_.data ? k_aggregate_{option}_{some}({text}) : k_aggregate_{option}_{none}()); }} \
                     k_sql_result_clear(&result_); \
                     ran_ ? k_aggregate_{id}_{success}(k_aggregate_{tuple}_tuple(changed_, names_, cells_)) : k_aggregate_{id}_{failure}(error_); }}))",
                    database = args[0],
                    ticket = args[1],
                    sql = args[2],
                    kinds = args[3],
                    values = args[4],
                ))
            }
            _ => Err(format!("Unsupported SQL operation {operation}")),
        }
    }
}
