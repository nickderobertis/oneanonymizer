"""Synthetic identifiers: their values, written forms, and the lines that carry them.

Every value comes from the fixed word lists below and a seeded RNG; nothing is read from
any record. ``render`` style 0 is an identifier's canonical form and the other styles are
the reformattings a known value has to be recognised through.
"""

from __future__ import annotations

import random

SIZES = {"300": (300, 5), "1500": (1500, 25), "6000": (6000, 100)}
ADDED_SHARE = 0.8  # the rest of a diff's changed lines are deletions, which export nothing new

FIRST = ["Maria", "James", "Aaliyah", "Wei", "Priya", "Tomasz", "Ngozi", "Diego", "Hannah", "Kenji",
         "Fatima", "Oluwaseun", "Ingrid", "Rahul", "Beatriz", "Dmitri", "Siobhan", "Mateo", "Leilani", "Yusuf",
         "Carmen", "Elliot", "Anneliese", "Kwame", "Rosalind", "Thanh", "Gabriela", "Arjun", "Margit", "Desmond"]
LAST = ["Okonkwo", "Hartley", "Vasquez", "Lindqvist", "Nakamura", "Brennan", "Abernathy", "Kowalczyk",
        "Ferreira", "Haddad", "Mbeki", "Castellanos", "Whitfield", "Oyelaran", "Sorensen", "Delacroix",
        "Pemberton", "Iwasaki", "Raghunathan", "Albrecht", "Montgomery", "Szabo", "Quintero", "Fairbanks"]
STREETS = ["Willow Creek", "Maple", "Harborview", "Old Mill", "Juniper", "Cedar Ridge", "Lakeshore",
           "Saint Albans", "Ironwood", "Bramble", "Chestnut Hill", "Prospect"]
SUFFIX = ["Rd", "St", "Ave", "Blvd", "Lane", "Drive", "Court", "Way"]
CITIES = [("Dayton", "OH", "454"), ("Tucson", "AZ", "857"), ("Albany", "NY", "122"), ("Fresno", "CA", "937"),
          ("Raleigh", "NC", "276"), ("Boise", "ID", "837"), ("Spokane", "WA", "992"), ("Macon", "GA", "312")]
AREA = ["212", "312", "415", "617", "713", "503", "404", "614", "720", "919", "248", "520"]
MAILDOM = ["gmail.com", "yahoo.com", "outlook.com", "hotmail.com", "icloud.com", "aol.com"]
MONTHS = ["January", "February", "March", "April", "May", "June", "July", "August", "September",
          "October", "November", "December"]
TYPES = ["PERSON", "DOB", "MRN", "PHONE", "EMAIL", "ADDRESS", "SSN"]
KNOWN_PER_TYPE = {"PERSON": 8, "DOB": 6, "MRN": 6, "PHONE": 5, "EMAIL": 5, "ADDRESS": 5, "SSN": 5}


def make_value(kind: str, rng: random.Random) -> dict:
    """One synthetic identifier: its canonical form and the facts formats are made from."""
    if kind == "PERSON":
        return {"first": rng.choice(FIRST), "last": rng.choice(LAST)}
    if kind == "DOB":
        return {"y": rng.randint(1932, 2004), "m": rng.randint(1, 12), "d": rng.randint(1, 28)}
    if kind == "MRN":
        return {"n": rng.randint(1_000_000, 99_999_999)}
    if kind == "PHONE":
        return {"a": rng.choice(AREA), "x": str(rng.randint(201, 989)), "l": f"{rng.randint(0, 9999):04d}"}
    if kind == "EMAIL":
        f, last = rng.choice(FIRST).lower(), rng.choice(LAST).lower()
        local = rng.choice([f"{f}.{last}", f"{f[0]}{last}{rng.randint(1, 99)}", f"{f}_{last}"])
        return {"local": local, "dom": rng.choice(MAILDOM)}
    if kind == "ADDRESS":
        city, st, zp = rng.choice(CITIES)
        return {"num": rng.randint(12, 9899), "street": rng.choice(STREETS), "suf": rng.choice(SUFFIX),
                "city": city, "st": st, "zip": f"{zp}{rng.randint(10, 99)}"}
    if kind == "SSN":
        area = rng.choice([a for a in range(1, 666)])
        return {"a": f"{area:03d}", "g": f"{rng.randint(1, 99):02d}", "s": f"{rng.randint(1, 9999):04d}"}
    raise ValueError(kind)


def render(kind: str, v: dict, style: int) -> str:
    """A written form of the identifier; ``style`` 0 is canonical, others are reformattings."""
    if kind == "PERSON":
        return [f"{v['first']} {v['last']}", f"{v['last']}, {v['first']}", f"{v['first'].upper()} {v['last'].upper()}"][style % 3]
    if kind == "DOB":
        y, m, d = v["y"], v["m"], v["d"]
        return [f"{y:04d}-{m:02d}-{d:02d}", f"{m:02d}/{d:02d}/{y:04d}", f"{MONTHS[m - 1]} {d}, {y}"][style % 3]
    if kind == "MRN":
        return [f"{v['n']:08d}", f"MRN-{v['n']}", f"{v['n']:08d}"][style % 3]
    if kind == "PHONE":
        return [f"({v['a']}) {v['x']}-{v['l']}", f"{v['a']}-{v['x']}-{v['l']}", f"+1 {v['a']} {v['x']} {v['l']}"][style % 3]
    if kind == "EMAIL":
        s = f"{v['local']}@{v['dom']}"
        return [s, s.upper() if style % 3 == 1 else s, s][style % 3]
    if kind == "ADDRESS":
        return [f"{v['num']} {v['street']} {v['suf']}, {v['city']}, {v['st']} {v['zip']}",
                f"{v['num']} {v['street']} {v['suf']}",
                f"{v['num']} {v['street'].upper()} {v['suf'].upper()}, {v['city'].upper()} {v['st']}"][style % 3]
    if kind == "SSN":
        return [f"{v['a']}-{v['g']}-{v['s']}", f"{v['a']} {v['g']} {v['s']}", f"{v['a']}{v['g']}{v['s']}"][style % 3]
    raise ValueError(kind)


KEY = {"PERSON": ["patient_name", "full_name", "name"], "DOB": ["dob", "birth_date", "date_of_birth"],
       "MRN": ["mrn", "medical_record_number", "chart_id"], "PHONE": ["phone", "contact_phone", "mobile"],
       "EMAIL": ["email", "contact_email", "patient_email"], "ADDRESS": ["address", "home_address", "street"],
       "SSN": ["ssn", "social_security", "tax_id"]}
NEUTRAL_KEY = ["value", "field_a", "expected", "sample", "arg", "x"]


def carrier(lang: str, kind: str, text: str, context: bool, rng: random.Random) -> str:
    """A source line holding ``text`` in a shape a leaking change would write it in."""
    key = rng.choice(KEY[kind]) if context else rng.choice(NEUTRAL_KEY)
    esc = text.replace('"', '\\"')
    words = key.replace("_", " ")
    shapes = {
        "py": [f'    "{key}": "{esc}",', f'{key} = "{esc}"', f'    # {words}: {text}', f'    logger.info("{key} %s", "{esc}")'],
        "rs": [f'        {key}: "{esc}".to_string(),', f'    let {key} = "{esc}";', f'    // {words}: {text}',
               f'    assert_eq!(row.{key}, "{esc}");'],
        "ts": [f'  {key}: "{esc}",', f'const {key} = "{esc}";', f'  // {words}: {text}', f'  expect(row.{key}).toBe("{esc}");'],
        "yaml": [f'  {key}: "{esc}"', f'    - {key}: {text}', f'# {words}: {text}'],
        "md": [f'- {words}: {text}', f'The {words} is {text}.', f'| {key} | {text} |'],
    }
    return rng.choice(shapes[lang])


def known_values(seed: int = 1000) -> dict[str, list[dict]]:
    """The values a sealed session is known to have read: ``KNOWN_PER_TYPE`` of each type."""
    rng = random.Random(seed)
    return {kind: [make_value(kind, rng) for _ in range(count)] for kind, count in KNOWN_PER_TYPE.items()}
