// Writes testdata/locale_reference.txt: what ICU, the library of Unicode, prints for each locale of
// std.locale. tests/locale.rs compares std.locale with it.
//
//     node tools/locale_reference.js
//
// Node must carry the same version of the language data as src/locale_data.kes, or a newer one.
'use strict';
const fs = require('fs');
const path = require('path');

const root = path.join(__dirname, '..');
const data = fs.readFileSync(path.join(root, 'src', 'locale_data.kes'), 'utf8');
const wanted = /CLDR ([\d.]+)/.exec(data)[1].split('.')[0];
if (process.versions.cldr.split('.')[0] !== wanted) {
  console.error(`This Node has CLDR ${process.versions.cldr}, and the data has ${wanted}.`);
  process.exit(1);
}
const tags = [...data.matchAll(/^ {4}"([\w-]+)\|/gm)].map(match => match[1]);
const day = new Date(Date.UTC(2026, 2, 5, 14, 5, 9));

const lines = tags.map(tag => {
  const number = options => new Intl.NumberFormat(tag, { signDisplay: 'negative', ...options });
  const money = currency => number({ style: 'currency', currency });
  const date = options => new Intl.DateTimeFormat(tag, { timeZone: 'UTC', calendar: 'gregory', ...options }).format(day);
  const relative = new Intl.RelativeTimeFormat(tag);
  const plural = new Intl.PluralRules(tag);
  return [
    tag,
    number({}).format(1234567.891), number({}).format(-1234), number({ style: 'percent' }).format(0.256),
    money('EUR').format(1234.5), money('EUR').format(-0.5), money('USD').format(1234567), money('JPY').format(1250), money('CHF').format(12.5),
    ...['short', 'medium', 'long', 'full'].map(dateStyle => date({ dateStyle })),
    date({ month: 'short', day: 'numeric' }), date({ month: 'long', year: 'numeric' }),
    date({ timeStyle: 'short' }), date({ timeStyle: 'medium' }), date({ dateStyle: 'medium', timeStyle: 'short' }),
    relative.format(-2, 'hour'), relative.format(5, 'day'), relative.format(-1, 'week'), relative.format(3, 'year'),
    [0, 1, 2, 3, 5, 11, 21, 22, 25, 100, 101, 1000000].map(n => plural.select(n)).join(' '),
    String(new Intl.Locale(tag).maximize().getWeekInfo().firstDay - 1),
  ].join('|');
});
fs.writeFileSync(path.join(root, 'testdata', 'locale_reference.txt'), `${lines.join('\n')}\n`);
console.log(`${lines.length} locales from ICU ${process.versions.icu}`);
