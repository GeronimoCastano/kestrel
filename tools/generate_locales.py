#!/usr/bin/env python3
"""Writes src/locale_data.kes from the language data of Unicode (CLDR).

    python3 tools/generate_locales.py FOLDER          writes the file
    python3 tools/generate_locales.py FOLDER --check  fails when the file is out of date

FOLDER holds the npm packages cldr-core, cldr-numbers-full and cldr-dates-full of one version,
each unpacked into a folder of its name.

A locale is one line. `|` parts its fields, `~` the items of a field, and an empty field has the
value of the parent, which the second field names. A field `<` has the value of the field before
it. src/locale.kes reads the lines.
"""

import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
OUT = ROOT / "src" / "locale_data.kes"

TAGS = """en en-GB en-CA en-AU en-IN en-IE en-NZ en-ZA de de-AT de-CH fr fr-BE fr-CA fr-CH es es-419 es-AR es-CL
es-CO es-MX es-US pt pt-PT it it-CH nl nl-BE sv nb nn da fi is et lv lt pl cs sk hu ro bg el hr sl sr sr-Latn bs
mk sq uk ru be kk ka hy az tr he ar ar-AE ar-EG ar-MA fa ur ps hi bn ta te mr gu kn ml pa ne si th vi id ms fil km
lo my ko ja zh zh-Hant zh-Hant-HK sw zu so ha ig yo af am ca eu gl ga cy mn uz ky""".split()

RIGHT_TO_LEFT = {"ar", "fa", "he", "ps", "ur"}

CURRENCIES = """USD EUR GBP JPY CNY INR KRW BRL CAD AUD NZD MXN CHF SEK NOK DKK ISK PLN CZK HUF RON BGN RSD UAH RUB
TRY ILS EGP AED SAR MAD NGN KES ZAR GHS PKR BDT LKR NPR THB VND IDR MYR PHP SGD HKD TWD ARS CLP COP PEN KZT GEL
AMD AZN IRR IQD KWD BHD QAR OMR JOD LBP DZD TND""".split()

CATEGORIES = ["zero", "one", "two", "few", "many", "other"]
UNITS = ["minute", "hour", "day", "week", "month", "year"]
DAYS = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"]


def load(*parts):
    with open(pathlib.Path(sys.argv[1]).joinpath(*parts), encoding="utf-8") as file:
        return json.load(file)


def parent_of(tag, parents):
    """The nearest locale in TAGS that `tag` takes its data from, or an empty text."""
    while True:
        up = parents.get(tag) or (tag.rsplit("-", 1)[0] if "-" in tag else "und")
        if up == "und" or ("-" in tag and up not in TAGS and "-" not in up):
            return ""
        if up in TAGS:
            return up
        tag = up


def money_pattern(pattern):
    """`-¤0`: the sign, the symbol and the amount, for a negative amount and then for any other."""
    parts = re.sub(r"#,##(,##)?0\.00", "0", pattern).split(";")
    return f"{parts[0]}~{parts[1] if len(parts) > 1 else '-' + parts[0]}"


def apart(pattern):
    """The same pattern with a space between a symbol of letters and the digits."""
    return pattern.replace("¤0", "¤\u00a00").replace("0¤", "0\u00a0¤")


def group_size(pattern):
    return "2" if "#,##,##0" in pattern else "3"


def whole_numbers(rule):
    """A plural rule for whole numbers, as `n%10=2..4&n%100!=12..14`, with `/` for `or`.

    Whole numbers have no digits after the point: f, t, v and e are 0, and i is n.
    """
    ways = []
    for way in rule.split("@")[0].split(" or "):
        tests, holds = [], True
        for test in way.split(" and "):
            if not test.strip():
                continue
            what, mod, sign, values = re.fullmatch(r"(\w)(?: % (\d+))? (!?=) ([\d.,]+)", test.strip()).groups()
            if what in "ftve":
                zero = any(int(v.split("..")[0]) <= 0 <= int(v.split("..")[-1]) for v in values.split(","))
                holds = holds and zero == (sign == "=")
            else:
                tests.append(f"n{'%' + mod if mod else ''}{sign}{values}")
        if holds and tests:
            ways.append("&".join(tests))
    return "/".join(dict.fromkeys(ways))


class Data:
    def __init__(self):
        core = lambda name: load("cldr-core", "supplemental", f"{name}.json")["supplemental"]
        self.parents = core("parentLocales")["parentLocales"]["parentLocale"]
        self.digits = core("numberingSystems")["numberingSystems"]
        self.plurals = core("plurals")["plurals-type-cardinal"]
        self.week = core("weekData")["weekData"]["firstDay"]
        self.likely = core("likelySubtags")["likelySubtags"]
        self.fractions = core("currencyData")["currencyData"]["fractions"]
        self.version = core("plurals")["version"]["_cldrVersion"]
        self.symbols = {}

    def region(self, tag):
        last = tag.rsplit("-", 1)[-1]
        if len(last) == 2 and last.isupper():
            return last
        return self.likely.get(tag, self.likely.get(tag.split("-")[0], "")).rsplit("-", 1)[-1]

    def currency(self, numbers, code):
        entry = numbers["currencies"].get(code, {})
        return entry.get("symbol", code)

    def fields(self, tag):
        numbers = load("cldr-numbers-full", "main", tag, "numbers.json")["main"][tag]["numbers"]
        numbers["currencies"] = load("cldr-numbers-full", "main", tag, "currencies.json")["main"][tag]["numbers"]["currencies"]
        calendar = load("cldr-dates-full", "main", tag, "ca-gregorian.json")["main"][tag]["dates"]["calendars"]["gregorian"]
        relative = load("cldr-dates-full", "main", tag, "dateFields.json")["main"][tag]["dates"]["fields"]
        system = numbers["defaultNumberingSystem"]
        signs = numbers[f"symbols-numberSystem-{system}"]
        money = numbers[f"currencyFormats-numberSystem-{system}"]
        era = calendar["eras"]["eraAbbr"]["1"]
        languages = [tag, tag.split("-")[0]]
        rules = next(self.plurals[name] for name in languages if name in self.plurals)

        def date(text):
            text = text if isinstance(text, str) else text["_value"]
            text = re.sub(r"G+", f"'{era}'", text)
            # Browsers show the narrow space of `2:05 PM` as a plain one too: a text with it looks the
            # same and equals nothing that a person types.
            return text.replace("cccc", "EEEE").replace("B", "a").replace("\u202f", " ")

        months, days = calendar["months"], calendar["days"]
        full = calendar["dateFormats"]["full"]
        alone = "cccc" in (full if isinstance(full, str) else full["_value"])
        week = days["stand-alone" if alone else "format"]["wide"]
        half = calendar["dayPeriods"]["format"]["abbreviated"]
        available = calendar["dateTimeFormats"]["availableFormats"]
        percent = re.sub(r"#,##(,##)?0", "0", numbers[f"percentFormats-numberSystem-{system}"]["standard"])
        kinds = [c for c in CATEGORIES if f"pluralRule-count-{c}" in rules and c != "other"]

        def ago(unit, when):
            forms = relative[unit][f"relativeTime-type-{when}"]
            found = [(c, forms.get(f"relativeTimePattern-count-{c}")) for c in CATEGORIES]
            other = dict(found)["other"]
            return "~".join(f"{c}={text}" for c, text in found if text and (c == "other" or text != other))

        region = self.region(tag)
        return [
            self.digits[system]["_digits"][0],
            signs["decimal"],
            signs["group"],
            signs["minusSign"],
            numbers["minimumGroupingDigits"],
            group_size(numbers[f"decimalFormats-numberSystem-{system}"]["standard"])
            + group_size(numbers[f"percentFormats-numberSystem-{system}"]["standard"])
            + group_size(money["standard"]),
            percent.replace("%", signs["percentSign"]),
            money_pattern(money["standard"]),
            apart(money_pattern(money.get("standard-alphaNextToNumber", money["standard"]))),
            signs.get("currencyDecimal", signs["decimal"]),
            signs.get("currencyGroup", signs["group"]),
            "~".join(f"{c}={self.currency(numbers, c)}" for c in CURRENCIES if self.currency(numbers, c) != c) or "-",
            *(date(calendar["dateFormats"][k]) for k in ("short", "medium", "long", "full")),
            date(available["MMMd"]),
            date(available["yMMMM"]),
            date(calendar["timeFormats"]["short"]),
            date(calendar["timeFormats"]["medium"]),
            *(calendar["dateTimeFormats-atTime"]["standard"][k].replace("'", "") for k in ("medium", "long")),
            "~".join(months["format"]["wide"][str(m)] for m in range(1, 13)),
            "~".join(months["stand-alone"]["wide"][str(m)] for m in range(1, 13)),
            "~".join(months["format"]["abbreviated"][str(m)] for m in range(1, 13)),
            "~".join(week[d] for d in DAYS),
            "~".join(days["stand-alone"]["wide"][d] for d in DAYS),
            "~".join(days["stand-alone"]["short"][d] for d in DAYS),
            f"{half['am']}~{half['pm']}".replace("\u202f", " "),
            str(DAYS.index(self.week.get(region, self.week["001"]))),
            "~".join(f"{c}:{whole_numbers(rules[f'pluralRule-count-{c}'])}" for c in kinds
                     if whole_numbers(rules[f"pluralRule-count-{c}"])) or "-",
            relative["second"]["relative-type-0"],
            *(ago(unit, when) for unit in UNITS for when in ("past", "future")),
        ]


def source():
    data = Data()
    rows, lines = {}, []
    for tag in TAGS:
        fields = data.fields(tag)
        assert not any(set(field) & set('|\n"\\') for field in fields) and all(fields), (tag, fields)
        rows[tag] = fields
    for tag in TAGS:
        parent = parent_of(tag, data.parents)
        shown = ["" if parent and rows[parent][i] == field else "<" if i and rows[tag][i - 1] == field and len(field) > 1
                 else field for i, field in enumerate(rows[tag])]
        lines.append("|".join([tag, parent, *shown]).rstrip("|"))
    small = "~".join(f"{code}={entry['_digits']}" for code, entry in sorted(data.fractions.items())
                     if code != "DEFAULT" and entry["_digits"] != "2")
    table = "".join(f"        {json.dumps(line, ensure_ascii=False)},\n" for line in lines)
    return f"""// Generated by tools/generate_locales.py from CLDR {data.version}. Do not edit.
//
// How each language writes numbers, dates and amounts. The generator explains the fields, and
// std.locale reads them. The data comes from Unicode; licenses/UNICODE.txt has its terms.

/// The locales, one for each line.
public const LOCALES : List[String] =
    [
{table}    ]

/// The digits after the point of the currencies that do not have two.
public const DIGITS : String =
    {json.dumps(small)}
"""


def main():
    text = source()
    if "--check" in sys.argv:
        if OUT.read_text(encoding="utf-8") != text:
            sys.exit(f"{OUT.name} is out of date: run tools/generate_locales.py")
        return
    OUT.write_text(text, encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}: {len(TAGS)} locales, {len(text.encode())} bytes")


if __name__ == "__main__":
    main()
