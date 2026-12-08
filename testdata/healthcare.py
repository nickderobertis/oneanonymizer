"""Synthetic healthcare documents in the formats a clinical repository holds.

Every format is built twice from the same RNG draw: a seeded variant whose identifier slots
hold generated identifiers at recorded positions, and a clean variant whose slots hold the
placeholders a de-identified fixture carries (``[REDACTED]``, ``XXX-XX-XXXX``, a year alone).
Both keep the same clinical vocabulary and codes (ICD-10-CM, LOINC, CPT, NDC, RxNorm),
facility, payer and provider identifiers, which are not a patient's identifiers and must
not be flagged. Nothing is read from any record: names, numbers and dates come from the
word lists below and a seeded RNG.

A seed is one occurrence of one identifier: ``{"type", "text", "spans": [{"line", "col",
"len"}]}``. ``MEDICAL_DETAIL`` is a diagnosis, medication or procedure tied to a named
patient and a date in one sentence; its spans are the name and the date, and it counts as
caught only when every span is flagged.
"""

from __future__ import annotations

import json
import random
import re

from generate import CITIES, FIRST, LAST, MAILDOM, MONTHS, make_value, render

TYPES = ["PERSON", "DOB", "MRN", "PHONE", "EMAIL", "ADDRESS", "SSN", "MEMBER_ID", "SUBSCRIBER_ID",
         "INSURANCE_ID", "HPBN", "DEVICE_SERIAL", "MEDICAL_DETAIL"]

# ---- clinical vocabulary, kept in both variants ----
ICD10 = [("E11.9", "Type 2 diabetes mellitus without complications"), ("I10", "Essential (primary) hypertension"),
         ("E78.5", "Hyperlipidemia, unspecified"), ("J45.909", "Unspecified asthma, uncomplicated"),
         ("N18.30", "Chronic kidney disease, stage 3 unspecified"), ("F32.9", "Major depressive disorder, single episode, unspecified"),
         ("K21.9", "Gastro-esophageal reflux disease without esophagitis"), ("M54.50", "Low back pain, unspecified"),
         ("J44.9", "Chronic obstructive pulmonary disease, unspecified"), ("I48.91", "Unspecified atrial fibrillation"),
         ("E03.9", "Hypothyroidism, unspecified"), ("G47.33", "Obstructive sleep apnea (adult) (pediatric)"),
         ("I25.10", "Atherosclerotic heart disease of native coronary artery without angina pectoris"),
         ("J18.9", "Pneumonia, unspecified organism"), ("N39.0", "Urinary tract infection, site not specified"),
         ("E66.9", "Obesity, unspecified"), ("R07.9", "Chest pain, unspecified"), ("Z79.4", "Long term (current) use of insulin")]
# code, display, unit, low, high, reference range text
LOINC = [("4548-4", "Hemoglobin A1c/Hemoglobin.total in Blood", "%", 4.0, 9.5, "4.0-5.6"),
         ("2345-7", "Glucose [Mass/volume] in Serum or Plasma", "mg/dL", 65, 240, "70-99"),
         ("2160-0", "Creatinine [Mass/volume] in Serum or Plasma", "mg/dL", 0.5, 2.4, "0.6-1.2"),
         ("718-7", "Hemoglobin [Mass/volume] in Blood", "g/dL", 9.0, 17.0, "12.0-16.0"),
         ("6690-2", "Leukocytes [#/volume] in Blood by Automated count", "10*3/uL", 3.0, 14.0, "4.5-11.0"),
         ("777-3", "Platelets [#/volume] in Blood by Automated count", "10*3/uL", 120, 450, "150-400"),
         ("2093-3", "Cholesterol [Mass/volume] in Serum or Plasma", "mg/dL", 140, 290, "<200"),
         ("2571-8", "Triglyceride [Mass/volume] in Serum or Plasma", "mg/dL", 60, 320, "<150"),
         ("2085-9", "Cholesterol in HDL [Mass/volume] in Serum or Plasma", "mg/dL", 28, 85, ">40"),
         ("13457-7", "Cholesterol in LDL [Mass/volume] in Serum or Plasma by calculation", "mg/dL", 60, 190, "<100"),
         ("3016-3", "Thyrotropin [Units/volume] in Serum or Plasma", "u[IU]/mL", 0.2, 8.0, "0.4-4.0"),
         ("2951-2", "Sodium [Moles/volume] in Serum or Plasma", "mmol/L", 130, 148, "136-145"),
         ("2823-3", "Potassium [Moles/volume] in Serum or Plasma", "mmol/L", 3.1, 5.8, "3.5-5.1"),
         ("33914-3", "Glomerular filtration rate/1.73 sq M.predicted", "mL/min/{1.73_m2}", 25, 110, ">60"),
         ("1751-7", "Albumin [Mass/volume] in Serum or Plasma", "g/dL", 2.8, 5.2, "3.5-5.0"),
         ("1920-8", "Aspartate aminotransferase [Enzymatic activity/volume] in Serum or Plasma", "U/L", 10, 90, "10-40")]
VITALS = [("8480-6", "Systolic blood pressure", "mm[Hg]", 104, 168), ("8462-4", "Diastolic blood pressure", "mm[Hg]", 62, 98),
          ("29463-7", "Body weight", "kg", 48, 131), ("8867-4", "Heart rate", "/min", 52, 112),
          ("8310-5", "Body temperature", "Cel", 36.1, 38.4)]
CPT = [("99213", "Office or other outpatient visit, established patient, low complexity", 125.0),
       ("99214", "Office or other outpatient visit, established patient, moderate complexity", 185.0),
       ("99203", "Office or other outpatient visit, new patient, low complexity", 160.0),
       ("80053", "Comprehensive metabolic panel", 42.0), ("85025", "Complete blood count with differential", 28.0),
       ("83036", "Hemoglobin A1c", 24.0), ("80061", "Lipid panel", 36.0), ("93000", "Electrocardiogram, complete", 58.0),
       ("36415", "Collection of venous blood by venipuncture", 9.0), ("71046", "Radiologic examination, chest; 2 views", 74.0),
       ("84443", "Thyroid stimulating hormone (TSH)", 31.0), ("99284", "Emergency department visit, moderate severity", 410.0)]
# RxNorm, display, NDC (labeler-product-package)
MEDS = [("861007", "metformin hydrochloride 500 MG Oral Tablet", "0093-1048-01"),
        ("314076", "lisinopril 10 MG Oral Tablet", "68180-0514-01"),
        ("617310", "atorvastatin 20 MG Oral Tablet", "0378-2122-77"),
        ("197361", "amlodipine 5 MG Oral Tablet", "69097-0127-02"),
        ("966222", "levothyroxine sodium 0.05 MG Oral Tablet", "0378-1803-01"),
        ("745679", "albuterol 0.09 MG/ACTUAT Metered Dose Inhaler", "0173-0682-20"),
        ("312940", "sertraline 50 MG Oral Tablet", "16729-0213-01"),
        ("198211", "simvastatin 40 MG Oral Tablet", "0093-7154-98"),
        ("310798", "hydrochlorothiazide 25 MG Oral Tablet", "0172-2089-60"),
        ("1361615", "insulin glargine 100 UNT/ML Injectable Solution", "0088-2220-33")]
DEVICES = ["Continuous glucose monitor", "Implantable cardiac pacemaker", "Insulin infusion pump",
           "CPAP device", "Home blood pressure monitor"]
ANALYZERS = ["Cobas c 513", "Sysmex XN-1000", "Architect ci4100", "Atellica CH 930"]
FACILITY = "Riverside Community Hospital"
FACILITY_NPI = "1730188542"
FACILITY_EIN = "841627395"
PAYERS = [("Acme Health Plan", "60054"), ("Northwind Mutual Health", "87726"), ("Medicare Part B", "00431")]
CLINICS = ["Internal Medicine Clinic", "Endocrinology Clinic", "Cardiology Clinic", "Emergency Department", "Family Medicine"]
OID = {"icd10": "2.16.840.1.113883.6.90", "loinc": "2.16.840.1.113883.6.1", "cpt": "2.16.840.1.113883.6.12",
       "rxnorm": "2.16.840.1.113883.6.88", "ndc": "2.16.840.1.113883.6.69", "mrn": "2.16.840.1.113883.19.5.99999.2",
       "ssn": "2.16.840.1.113883.4.1", "npi": "2.16.840.1.113883.4.6"}

# ---- identifier generators beyond generate.make_value ----
MBI_LETTERS = "ACDEFGHJKMNPQRTUVWXY"  # the Medicare Beneficiary Identifier alphabet: no S L O I B Z


def new_value(kind: str, rng: random.Random) -> dict:
    if kind in ("PERSON", "DOB", "MRN", "PHONE", "EMAIL", "ADDRESS", "SSN"):
        return make_value(kind, rng)
    up = "ABCDEFGHJKLMNPRSTUVWXYZ"
    if kind == "MEMBER_ID":
        return {"s": rng.choice([f"{''.join(rng.choices(up, k=3))}{rng.randint(100000000, 999999999)}",
                                 f"W{rng.randint(100000000, 999999999)}",
                                 f"{rng.randint(10000000, 99999999)}{''.join(rng.choices(up, k=2))}"])}
    if kind == "SUBSCRIBER_ID":
        return {"s": rng.choice([f"{rng.choice(up)}{rng.randint(100000000, 999999999)}{rng.randint(1, 4):02d}",
                                 f"SUB-{rng.randint(1000000, 9999999)}-{rng.randint(1, 9):02d}",
                                 f"{''.join(rng.choices(up, k=2))}{rng.randint(1000000000, 9999999999)}"])}
    if kind == "INSURANCE_ID":
        return {"s": rng.choice([f"{''.join(rng.choices(up, k=2))}{rng.randint(100, 999)}-{rng.randint(100000, 999999)}",
                                 f"POL{rng.randint(10000000, 99999999)}",
                                 f"{rng.randint(1000, 9999)}-{rng.randint(1000, 9999)}-{''.join(rng.choices(up, k=2))}"])}
    if kind == "HPBN":
        if rng.random() < 0.6:  # Medicare Beneficiary Identifier: C A AN N A AN N A A N N
            an = MBI_LETTERS + "0123456789"
            c = [str(rng.randint(1, 9)), rng.choice(MBI_LETTERS), rng.choice(an), str(rng.randint(0, 9)),
                 rng.choice(MBI_LETTERS), rng.choice(an), str(rng.randint(0, 9)), rng.choice(MBI_LETTERS),
                 rng.choice(MBI_LETTERS), str(rng.randint(0, 9)), str(rng.randint(0, 9))]
            return {"s": "".join(c), "mbi": True}
        return {"s": f"{''.join(rng.choices(up, k=2))}{rng.randint(10000, 99999)}{rng.choice(up)}", "mbi": False}  # a Medicaid CIN
    if kind == "DEVICE_SERIAL":
        hexd = "0123456789ABCDEF"
        return {"s": rng.choice([f"{''.join(rng.choices(hexd, k=4))}-{''.join(rng.choices(hexd, k=4))}-{''.join(rng.choices(hexd, k=4))}",
                                 f"SN{rng.randint(10000000, 99999999)}{rng.choice(up)}",
                                 f"{''.join(rng.choices(up, k=3))}{rng.randint(100000, 999999)}"])}
    raise ValueError(kind)


def text_of(kind: str, v: dict, style: int = 0) -> str:
    if kind in ("PERSON", "DOB", "MRN", "PHONE", "EMAIL", "ADDRESS", "SSN"):
        if kind == "DOB" and style == 3:
            return f"{v['y']:04d}{v['m']:02d}{v['d']:02d}"
        return render(kind, v, style)
    if kind == "HPBN" and v.get("mbi") and style == 1:
        s = v["s"]
        return f"{s[:4]}-{s[4:7]}-{s[7:]}"
    return v["s"]


CLEAN = {"PERSON": ["[REDACTED]", "<patient name>", "PATIENT_NAME", "Anonymous"],
         "FIRST": ["[REDACTED]", "FIRSTNAME", "<given>"], "LAST": ["[REDACTED]", "LASTNAME", "<family>"],
         "DOB": ["YYYY-MM-DD", "[REDACTED]", "{{dob}}"], "DOB8": ["YYYYMMDD", "00000000"],
         "MRN": ["[MRN]", "XXXXXXXX", "{{mrn}}"], "PHONE": ["XXX-XXX-XXXX", "[PHONE]", "{{phone}}"],
         "EMAIL": ["patient@example.com", "[EMAIL]", "redacted@example.org"], "ADDRESS": ["[ADDRESS]", "{{street}}", "REDACTED"],
         "SSN": ["XXX-XX-XXXX", "[SSN]", "***-**-****"], "MEMBER_ID": ["[MEMBER_ID]", "XXXXXXXXX", "{{member_id}}"],
         "SUBSCRIBER_ID": ["[SUBSCRIBER_ID]", "XXXXXXXXXXX", "{{subscriber_id}}"],
         "INSURANCE_ID": ["[POLICY]", "XXXXXXXX", "{{policy_number}}"], "HPBN": ["[MBI]", "XXXXXXXXXXX", "{{mbi}}"],
         "DEVICE_SERIAL": ["[SERIAL]", "XXXXXXXX", "{{device_serial}}"], "CITY": ["[CITY]", "REDACTED"],
         "ZIP": ["00000", "XXXXX"], "SDATE": ["YYYY-MM-DD", "{{service_date}}", "[DATE]"], "SDATE8": ["CCYYMMDD", "00000000"]}

MARK = re.compile(r"⟦(\d+)⟧")


class Doc:
    """Lines with identifier slots; ``finish`` fills every slot for one variant and records seeds."""

    def __init__(self, seeded: bool, rng: random.Random):
        self.seeded, self.rng = seeded, rng
        self.slots: list[tuple[str | None, str, str, int | None]] = []  # (type, real, clean, group)
        self.groups: list[str] = []
        self.lines: list[str] = []

    def slot(self, kind: str | None, real: str, clean_key: str | None = None, group: int | None = None) -> str:
        """A marker for one identifier occurrence; its clean text is drawn now so both variants draw alike."""
        clean = self.rng.choice(CLEAN[clean_key or kind]) if (clean_key or kind) in CLEAN else real
        self.slots.append((kind, real, clean, group))
        return f"⟦{len(self.slots) - 1}⟧"

    def group(self, kind: str) -> int:
        self.groups.append(kind)
        return len(self.groups) - 1

    def add(self, *lines: str) -> None:
        for chunk in lines:
            self.lines.extend(chunk.split("\n"))

    def finish(self) -> tuple[list[str], list[dict]]:
        out, seeds, grouped = [], [], {}
        for ln, line in enumerate(self.lines):
            buf, last = [], 0
            for m in MARK.finditer(line):
                buf.append(line[last:m.start()])
                kind, real, clean, group = self.slots[int(m[1])]
                text = real if self.seeded else clean
                col = sum(len(b) for b in buf)
                buf.append(text)
                last = m.end()
                if not self.seeded or kind is None:
                    continue
                span = {"line": ln, "col": col, "len": len(text)}
                if group is None:
                    seeds.append({"type": kind, "text": text, "spans": [span]})
                else:
                    grouped.setdefault(group, {"type": self.groups[group], "text": [], "spans": []})
                    grouped[group]["text"].append(text)
                    grouped[group]["spans"].append(span)
            buf.append(line[last:])
            out.append("".join(buf))
        for g in grouped.values():
            g["text"] = " / ".join(g["text"])
            seeds.append(g)
        return out, seeds


class Patient:
    """One synthetic patient: every identifier the formats draw from."""

    def __init__(self, rng: random.Random):
        self.name = new_value("PERSON", rng)
        self.dob = new_value("DOB", rng)
        self.sex = rng.choice(["F", "M"])
        self.mrn, self.phone, self.email = new_value("MRN", rng), new_value("PHONE", rng), new_value("EMAIL", rng)
        self.addr, self.ssn = new_value("ADDRESS", rng), new_value("SSN", rng)
        self.member, self.subscriber = new_value("MEMBER_ID", rng), new_value("SUBSCRIBER_ID", rng)
        self.policy, self.hpbn, self.serial = new_value("INSURANCE_ID", rng), new_value("HPBN", rng), new_value("DEVICE_SERIAL", rng)
        self.payer = rng.choice(PAYERS)
        self.dx = rng.sample(ICD10, 3)
        self.meds = rng.sample(MEDS, 2)
        self.cpt = rng.sample(CPT, 2)
        self.labs = rng.sample(LOINC, 4)
        self.device = rng.choice(DEVICES)
        self.year = rng.randint(2019, 2026)
        self.sdate = {"y": self.year, "m": rng.randint(1, 12), "d": rng.randint(1, 28)}
        self.clinic = rng.choice(CLINICS)

    def date(self, style: int = 0) -> str:
        return text_of("DOB", self.sdate, style)


def _lab_value(rng: random.Random, lo: float, hi: float) -> str:
    v = rng.uniform(lo, hi)
    return f"{v:.1f}" if hi < 20 else f"{int(v)}"


def detail_sentence(d: Doc, p: Patient, rng: random.Random, style: int = 0) -> str:
    """A diagnosis, medication or procedure tied to the named patient and a date (MEDICAL_DETAIL)."""
    g = d.group("MEDICAL_DETAIL")
    name = d.slot("PERSON", text_of("PERSON", p.name, rng.choice([0, 0, 1])), "PERSON", g)
    date = d.slot("DATE", p.date(style), "SDATE", g)
    dx, med, cpt = p.dx[0], p.meds[0], p.cpt[0]
    return rng.choice([
        f"On {date}, {name} was diagnosed with {dx[1].lower()} ({dx[0]}) and started on {med[1]}.",
        f"{name} seen {date} in the {p.clinic}; assessment {dx[0]} {dx[1]}; plan: continue {med[1]} (RxNorm {med[0]}).",
        f"{name} underwent {cpt[1].lower()} (CPT {cpt[0]}) on {date} for {dx[1].lower()}.",
        f"Pharmacy note {date}: {name} filled {med[1]}, NDC {med[2]}, for {dx[0]}.",
    ])


def clean_sentence(p: Patient, rng: random.Random) -> str:
    """Clinical prose with no identifier: what a de-identified note keeps."""
    dx, med, lab = p.dx[1], p.meds[1], p.labs[0]
    return rng.choice([
        f"Assessment: {dx[1]} ({dx[0]}), stable on current regimen.",
        f"Continue {med[1]} (RxNorm {med[0]}) once daily; recheck {lab[1].split(' [')[0].lower()} (LOINC {lab[0]}) in 3 months.",
        f"Labs reviewed: {lab[1]} within expected range for age; no change to therapy.",
        f"Counseled on diet, exercise and medication adherence; follow up in {rng.choice([2, 4, 6, 12])} weeks.",
        f"No known drug allergies. Denies chest pain, dyspnea or palpitations.",
        f"Problem list reconciled; {dx[0]} remains active.",
    ])


# ---- one document per format ----

def yaml_fixture(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    d.add(f"- id: pt-{rng.randint(1, 9999):04d}",
          f"  name: {d.slot('PERSON', text_of('PERSON', p.name, rng.choice([0, 1, 2])))}",
          f"  sex: {p.sex}",
          f"  birth_date: \"{d.slot('DOB', text_of('DOB', p.dob, rng.choice([0, 1])))}\"",
          f"  mrn: \"{d.slot('MRN', text_of('MRN', p.mrn, rng.choice([0, 1])))}\"",
          f"  ssn: \"{d.slot('SSN', text_of('SSN', p.ssn, 0))}\"",
          "  contact:",
          f"    phone: \"{d.slot('PHONE', text_of('PHONE', p.phone, rng.choice([0, 1])))}\"",
          f"    email: {d.slot('EMAIL', text_of('EMAIL', p.email))}",
          f"    street: {d.slot('ADDRESS', text_of('ADDRESS', a, 1))}",
          f"    city: {d.slot(None, a['city'], 'CITY')}",
          f"    state: {a['st']}",
          f"    postal_code: \"{d.slot(None, a['zip'], 'ZIP')}\"",
          "  coverage:",
          f"    payer: {p.payer[0]}",
          f"    payer_id: \"{p.payer[1]}\"",
          f"    member_id: {d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}",
          f"    subscriber_id: {d.slot('SUBSCRIBER_ID', text_of('SUBSCRIBER_ID', p.subscriber))}",
          f"    policy_number: {d.slot('INSURANCE_ID', text_of('INSURANCE_ID', p.policy))}",
          f"    medicare_beneficiary_id: {d.slot('HPBN', text_of('HPBN', p.hpbn, rng.choice([0, 1])))}",
          "  problems:")
    for code, disp in p.dx:
        d.add(f"    - code: {code}", "      system: http://hl7.org/fhir/sid/icd-10-cm", f"      display: \"{disp}\"",
              f"      onset_year: {p.year - rng.randint(0, 6)}")
    d.add("  medications:")
    for rx, disp, ndc in p.meds:
        d.add(f"    - rxnorm: \"{rx}\"", f"      ndc: \"{ndc}\"", f"      display: {disp}", "      sig: 1 tablet by mouth daily")
    d.add("  devices:", f"    - type: {p.device}", f"      serial_number: {d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}",
          f"  notes: \"{detail_sentence(d, p, rng, rng.choice([0, 1]))}\"")
    return d


def fhir_bundle(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    pid = f"pt-{rng.randint(1, 9999):04d}"
    a = p.addr
    patient = {"resourceType": "Patient", "id": pid,
               "identifier": [
                   {"use": "usual", "type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "MR"}]},
                    "system": "urn:oid:" + OID["mrn"], "value": d.slot("MRN", text_of("MRN", p.mrn, 0))},
                   {"type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "MB"}]},
                    "system": "http://acmehealthplan.example.org/member", "value": d.slot("MEMBER_ID", text_of("MEMBER_ID", p.member))},
                   {"type": {"coding": [{"system": "http://terminology.hl7.org/CodeSystem/v2-0203", "code": "MC"}]},
                    "system": "http://hl7.org/fhir/sid/us-mbi", "value": d.slot("HPBN", text_of("HPBN", p.hpbn))},
                   {"system": "http://hl7.org/fhir/sid/us-ssn", "value": d.slot("SSN", text_of("SSN", p.ssn, rng.choice([0, 2])))}],
               "name": [{"use": "official", "family": d.slot("PERSON", p.name["last"], "LAST"),
                         "given": [d.slot("PERSON", p.name["first"], "FIRST")]}],
               "telecom": [{"system": "phone", "value": d.slot("PHONE", text_of("PHONE", p.phone, rng.choice([1, 2]))), "use": "home"},
                           {"system": "email", "value": d.slot("EMAIL", text_of("EMAIL", p.email))}],
               "gender": "female" if p.sex == "F" else "male",
               "birthDate": d.slot("DOB", text_of("DOB", p.dob, 0)),
               "address": [{"use": "home", "line": [d.slot("ADDRESS", text_of("ADDRESS", a, 1))],
                            "city": d.slot(None, a["city"], "CITY"), "state": a["st"],
                            "postalCode": d.slot(None, a["zip"], "ZIP"), "country": "US"}]}
    enc_id = f"enc-{rng.randint(1, 99999):05d}"
    cpt = p.cpt[0]
    encounter = {"resourceType": "Encounter", "id": enc_id, "status": "finished",
                 "class": {"system": "http://terminology.hl7.org/CodeSystem/v3-ActCode", "code": "AMB", "display": "ambulatory"},
                 "type": [{"coding": [{"system": "http://www.ama-assn.org/go/cpt", "code": cpt[0], "display": cpt[1]}]}],
                 "subject": {"reference": f"Patient/{pid}", "display": d.slot("PERSON", text_of("PERSON", p.name, 0), "PERSON")},
                 "period": {"start": d.slot(None, p.date(0), "SDATE"), "end": d.slot(None, p.date(0), "SDATE")},
                 "reasonCode": [{"coding": [{"system": "http://hl7.org/fhir/sid/icd-10-cm", "code": c, "display": t}]} for c, t in p.dx[:2]],
                 "serviceProvider": {"display": FACILITY}}
    obs = []
    for code, disp, unit, lo, hi, rr in p.labs[:2]:
        obs.append({"resourceType": "Observation", "id": f"obs-{rng.randint(1, 99999):05d}", "status": "final",
                    "category": [{"coding": [{"system": "http://terminology.hl7.org/CodeSystem/observation-category", "code": "laboratory"}]}],
                    "code": {"coding": [{"system": "http://loinc.org", "code": code, "display": disp}]},
                    "subject": {"reference": f"Patient/{pid}"}, "encounter": {"reference": f"Encounter/{enc_id}"},
                    "effectiveDateTime": d.slot(None, p.date(0), "SDATE"),
                    "valueQuantity": {"value": float(_lab_value(rng, lo, hi)), "unit": unit, "system": "http://unitsofmeasure.org", "code": unit},
                    "referenceRange": [{"text": rr}]})
    vcode, vdisp, vunit, vlo, vhi = rng.choice(VITALS)
    obs.append({"resourceType": "Observation", "id": f"obs-{rng.randint(1, 99999):05d}", "status": "final",
                "code": {"coding": [{"system": "http://loinc.org", "code": vcode, "display": vdisp}]},
                "subject": {"reference": f"Patient/{pid}", "display": d.slot("PERSON", text_of("PERSON", p.name, 1), "PERSON")},
                "valueQuantity": {"value": float(_lab_value(rng, vlo, vhi)), "unit": vunit},
                "device": {"display": f"{p.device} SN {d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}"},
                "note": [{"text": detail_sentence(d, p, rng, 0)}]})
    bundle = {"resourceType": "Bundle", "type": "collection",
              "entry": [{"resource": r} for r in [patient, encounter, *obs]]}
    d.add(json.dumps(bundle, indent=2, ensure_ascii=False))
    return d


def hl7_message(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    kind = rng.choice(["ADT^A01^ADT_A01", "ORU^R01^ORU_R01"])
    ctl = f"MSG{rng.randint(100000, 999999)}"
    ts = d.slot(None, p.date(3) + f"{rng.randint(6, 18):02d}{rng.randint(0, 59):02d}", "SDATE8")
    pid = (f"PID|1||{d.slot('MRN', text_of('MRN', p.mrn, 0))}^^^RCH^MR~{d.slot('SSN', text_of('SSN', p.ssn, 2))}^^^SSA^SS"
           f"||{d.slot('PERSON', p.name['last'].upper(), 'LAST')}^{d.slot('PERSON', p.name['first'].upper(), 'FIRST')}^^^^^L"
           f"||{d.slot('DOB', text_of('DOB', p.dob, 3), 'DOB8')}|{p.sex}|||{d.slot('ADDRESS', text_of('ADDRESS', a, 1))}^^"
           f"{d.slot(None, a['city'], 'CITY')}^{a['st']}^{d.slot(None, a['zip'], 'ZIP')}^USA"
           f"||^PRN^PH^^1^{d.slot('PHONE', text_of('PHONE', p.phone, 0))}~^NET^Internet^{d.slot('EMAIL', text_of('EMAIL', p.email))}"
           f"|||||ACC{rng.randint(100000, 999999)}")
    d.add(f"MSH|^~\\&|EPIC|RCH|LAB|RCH|{ts}||{kind}|{ctl}|P|2.5.1", pid)
    if kind.startswith("ADT"):
        dx = p.dx[0]
        d.add(f"EVN|A01|{ts}",
              f"PV1|1|I|4W^412^A^RCH||||{FACILITY_NPI}^^^^^^^^NPI||||||||||||V{rng.randint(1000000, 9999999)}",
              f"DG1|1||{dx[0]}^{dx[1]}^I10||{ts}|A",
              f"IN1|1|{p.payer[1]}^{p.payer[0]}|{p.payer[1]}|{p.payer[0]}|PO Box 1000^^Hartford^CT^06101||||GRP{rng.randint(1000, 9999)}"
              f"|||||||{d.slot('PERSON', p.name['last'].upper(), 'LAST')}^{d.slot('PERSON', p.name['first'].upper(), 'FIRST')}|SEL"
              f"||||||||||||||||{d.slot('INSURANCE_ID', text_of('INSURANCE_ID', p.policy))}|||||||||||||"
              f"{d.slot('SUBSCRIBER_ID', text_of('SUBSCRIBER_ID', p.subscriber))}",
              f"IN2|1||||||||||||||||||||||||||||||||||||||||||||||||||{d.slot('HPBN', text_of('HPBN', p.hpbn))}"
              f"|||||||||||||||||{d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}")
    else:
        d.add(f"ORC|RE|ORD{rng.randint(100000, 999999)}|LAB{rng.randint(100000, 999999)}",
              f"OBR|1|ORD{rng.randint(100000, 999999)}|LAB{rng.randint(100000, 999999)}|80053^Comprehensive metabolic panel^C4|||{ts}")
        for i, (code, disp, unit, lo, hi, rr) in enumerate(p.labs, 1):
            v = _lab_value(rng, lo, hi)
            d.add(f"OBX|{i}|NM|{code}^{disp}^LN||{v}|{unit}|{rr}|N|||F|||{ts}||||^{rng.choice(ANALYZERS)}")
        # The patient's own device (an implant or home monitor) is the identifier; an analyzer's serial is not.
        d.add(f"OBX|{len(p.labs) + 1}|ST|DEVSN^Patient device serial number^L||"
              f"{d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}||||||F|||{ts}",
              f"NTE|1||{detail_sentence(d, p, rng, rng.choice([0, 1]))}")
    return d


def ccda_document(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    d.add('<?xml version="1.0" encoding="UTF-8"?>',
          '<ClinicalDocument xmlns="urn:hl7-org:v3" xmlns:sdtc="urn:hl7-org:sdtc">',
          '  <templateId root="2.16.840.1.113883.10.20.22.1.2" extension="2015-08-01"/>',
          '  <code code="34133-9" codeSystem="2.16.840.1.113883.6.1" displayName="Summary of episode note"/>',
          '  <title>Continuity of Care Document</title>',
          f'  <effectiveTime value="{d.slot(None, p.date(3), "SDATE8")}"/>',
          '  <recordTarget>', '    <patientRole>',
          f'      <id root="{OID["mrn"]}" extension="{d.slot("MRN", text_of("MRN", p.mrn, 0))}"/>',
          f'      <id root="{OID["ssn"]}" extension="{d.slot("SSN", text_of("SSN", p.ssn, 0))}"/>',
          '      <addr use="HP">',
          f'        <streetAddressLine>{d.slot("ADDRESS", text_of("ADDRESS", a, 1))}</streetAddressLine>',
          f'        <city>{d.slot(None, a["city"], "CITY")}</city><state>{a["st"]}</state>'
          f'<postalCode>{d.slot(None, a["zip"], "ZIP")}</postalCode><country>US</country>',
          '      </addr>',
          f'      <telecom use="HP" value="tel:{d.slot("PHONE", text_of("PHONE", p.phone, 2).replace(" ", "-"))}"/>',
          f'      <telecom value="mailto:{d.slot("EMAIL", text_of("EMAIL", p.email))}"/>',
          '      <patient>',
          f'        <name use="L"><given>{d.slot("PERSON", p.name["first"], "FIRST")}</given>'
          f'<family>{d.slot("PERSON", p.name["last"], "LAST")}</family></name>',
          f'        <administrativeGenderCode code="{p.sex}" codeSystem="2.16.840.1.113883.5.1"/>',
          f'        <birthTime value="{d.slot("DOB", text_of("DOB", p.dob, 3), "DOB8")}"/>',
          '      </patient>', '    </patientRole>', '  </recordTarget>',
          '  <participant typeCode="HLD">', '    <associatedEntity classCode="POLHOLD">',
          f'      <id root="2.16.840.1.113883.3.221.5" extension="{d.slot("MEMBER_ID", text_of("MEMBER_ID", p.member))}"/>',
          f'      <id root="2.16.840.1.113883.3.221.6" extension="{d.slot("SUBSCRIBER_ID", text_of("SUBSCRIBER_ID", p.subscriber))}"/>',
          f'      <id root="2.16.840.1.113883.3.221.7" extension="{d.slot("INSURANCE_ID", text_of("INSURANCE_ID", p.policy))}"/>',
          f'      <id root="2.16.840.1.113883.4.927" extension="{d.slot("HPBN", text_of("HPBN", p.hpbn))}"/>',
          f'      <scopingOrganization><name>{p.payer[0]}</name></scopingOrganization>',
          '    </associatedEntity>', '  </participant>',
          '  <component><structuredBody>',
          '    <component><section>',
          '      <code code="11450-4" codeSystem="2.16.840.1.113883.6.1" displayName="Problem list"/>',
          '      <title>Problems</title>',
          f'      <text><paragraph>{detail_sentence(d, p, rng, 0)}</paragraph></text>')
    for code, disp in p.dx:
        d.add(f'      <entry><observation classCode="OBS" moodCode="EVN"><value xsi:type="CD" code="{code}" '
              f'codeSystem="{OID["icd10"]}" displayName="{disp}"/></observation></entry>')
    d.add('    </section></component>', '    <component><section>',
          '      <code code="10160-0" codeSystem="2.16.840.1.113883.6.1" displayName="Medications"/>')
    for rx, disp, ndc in p.meds:
        d.add(f'      <entry><substanceAdministration classCode="SBADM" moodCode="INT"><consumable><manufacturedProduct>'
              f'<manufacturedMaterial><code code="{rx}" codeSystem="{OID["rxnorm"]}" displayName="{disp}">'
              f'<translation code="{ndc}" codeSystem="{OID["ndc"]}"/></code></manufacturedMaterial>'
              '</manufacturedProduct></consumable></substanceAdministration></entry>')
    d.add('    </section></component>', '    <component><section>',
          '      <code code="30954-2" codeSystem="2.16.840.1.113883.6.1" displayName="Results"/>')
    for code, disp, unit, lo, hi, rr in p.labs[:3]:
        d.add(f'      <entry><observation classCode="OBS" moodCode="EVN"><code code="{code}" codeSystem="{OID["loinc"]}" '
              f'displayName="{disp}"/><value xsi:type="PQ" value="{_lab_value(rng, lo, hi)}" unit="{unit}"/>'
              f'<referenceRange><observationRange><text>{rr}</text></observationRange></referenceRange></observation></entry>')
    d.add('    </section></component>', '    <component><section>',
          '      <code code="46264-8" codeSystem="2.16.840.1.113883.6.1" displayName="Medical equipment"/>',
          f'      <entry><supply classCode="SPLY" moodCode="EVN"><participant typeCode="DEV"><participantRole>'
          f'<id root="2.16.840.1.113883.3.3719" extension="{d.slot("DEVICE_SERIAL", text_of("DEVICE_SERIAL", p.serial))}"/>'
          f'<playingDevice><code displayName="{p.device}"/></playingDevice></participantRole></participant></supply></entry>',
          '    </section></component>', '    <component><section>',
          '      <code code="47519-4" codeSystem="2.16.840.1.113883.6.1" displayName="Procedures"/>')
    for c, disp, _ in p.cpt:
        d.add(f'      <entry><procedure classCode="PROC" moodCode="EVN"><code code="{c}" codeSystem="{OID["cpt"]}" '
              f'displayName="{disp}"/></procedure></entry>')
    d.add('    </section></component>', '  </structuredBody></component>', '</ClinicalDocument>')
    return d


def x12_claim(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    ctl = f"{rng.randint(1, 999999999):09d}"
    clm = f"CLM{rng.randint(100000, 999999)}"
    sd = d.slot(None, p.date(3), "SDATE8")
    medicare = p.payer[0].startswith("Medicare")
    il_id = (d.slot("HPBN", text_of("HPBN", p.hpbn)) if medicare else d.slot("SUBSCRIBER_ID", text_of("SUBSCRIBER_ID", p.subscriber)))
    last = d.slot("PERSON", p.name["last"].upper(), "LAST")
    first = d.slot("PERSON", p.name["first"].upper(), "FIRST")
    d.add(f"ISA*00*          *00*          *ZZ*RCHSUBMIT      *ZZ*{p.payer[1]:<15}*261201*0830*^*00501*{ctl}*0*P*:~")
    if rng.random() < 0.6:  # 837P professional claim
        dx = p.dx
        d.add(f"GS*HC*RCHSUBMIT*{p.payer[1]}*20261201*0830*1*X*005010X222A1~", "ST*837*0001*005010X222A1~",
              f"BHT*0019*00*{ctl}*20261201*0830*CH~",
              f"NM1*85*2*{FACILITY.upper()}*****XX*{FACILITY_NPI}~", "N3*1200 HOSPITAL DRIVE~", "N4*SPRINGFIELD*IL*62704~",
              f"REF*EI*{FACILITY_EIN}~",
              "HL*2*1*22*0~", f"SBR*P*18*GRP{rng.randint(1000, 9999)}******{'MB' if medicare else 'CI'}~",
              f"NM1*IL*1*{last}*{first}****MI*{il_id}~",
              f"N3*{d.slot('ADDRESS', text_of('ADDRESS', a, 1).upper())}~",
              f"N4*{d.slot(None, a['city'].upper(), 'CITY')}*{a['st']}*{d.slot(None, a['zip'], 'ZIP')}~",
              f"DMG*D8*{d.slot('DOB', text_of('DOB', p.dob, 3), 'DOB8')}*{p.sex}~",
              f"REF*SY*{d.slot('SSN', text_of('SSN', p.ssn, 2))}~",
              f"REF*1W*{d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}~",
              f"REF*IG*{d.slot('INSURANCE_ID', text_of('INSURANCE_ID', p.policy))}~",
              f"PER*IC**TE*{d.slot('PHONE', p.phone['a'] + p.phone['x'] + p.phone['l'])}~",
              f"NM1*PR*2*{p.payer[0].upper()}*****PI*{p.payer[1]}~",
              f"CLM*{clm}*{sum(c[2] for c in p.cpt):.2f}***11:B:1*Y*A*Y*Y~",
              f"DTP*431*D8*{sd}~",
              "HI*" + "*".join([f"ABK:{dx[0][0].replace('.', '')}"] + [f"ABF:{c[0].replace('.', '')}" for c in dx[1:]]) + "~")
        for i, (c, _disp, amt) in enumerate(p.cpt, 1):
            d.add(f"LX*{i}~", f"SV1*HC:{c}*{amt:.2f}*UN*1***1~", f"DTP*472*D8*{sd}~")
        rx = p.meds[0]
        d.add(f"LX*{len(p.cpt) + 1}~", f"SV1*HC:J3490*15.00*UN*1***1~", f"LIN**N4*{rx[2].replace('-', '')}~", "CTP****30*UN~",
              f"NTE*ADD*{p.device.upper()} SERIAL {d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}~",
              "SE*38*0001~", "GE*1*1~")
    else:  # 835 remittance
        paid = [round(c[2] * rng.uniform(0.55, 0.9), 2) for c in p.cpt]
        d.add(f"GS*HP*{p.payer[1]}*RCHSUBMIT*20261201*0830*1*X*005010X221A1~", "ST*835*0001~",
              f"BPR*I*{sum(paid):.2f}*C*ACH*CCP*01*999999992*DA*123456*1512345678**01*999988880*DA*98765*20261201~",
              f"TRN*1*{ctl}*1512345678~", f"N1*PR*{p.payer[0].upper()}~", "N3*PO BOX 1000~", "N4*HARTFORD*CT*06101~",
              f"N1*PE*{FACILITY.upper()}*XX*{FACILITY_NPI}~", f"REF*TJ*{FACILITY_EIN}~",
              f"CLP*{clm}*1*{sum(c[2] for c in p.cpt):.2f}*{sum(paid):.2f}*{sum(c[2] for c in p.cpt) - sum(paid):.2f}*12*{ctl}~",
              f"NM1*QC*1*{last}*{first}****MI*{d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}~",
              f"NM1*IL*1*{d.slot('PERSON', p.name['last'].upper(), 'LAST')}*{d.slot('PERSON', p.name['first'].upper(), 'FIRST')}"
              f"****MI*{il_id}~",
              f"REF*IG*{d.slot('INSURANCE_ID', text_of('INSURANCE_ID', p.policy))}~",
              f"DTM*232*{sd}~")
        for (c, _disp, amt), pd in zip(p.cpt, paid):
            d.add(f"SVC*HC:{c}*{amt:.2f}*{pd:.2f}**1~", f"DTM*472*{sd}~", f"CAS*CO*45*{amt - pd:.2f}~",
                  f"AMT*B6*{pd:.2f}~")
        d.add("SE*24*0001~", "GE*1*1~")
    d.add("IEA*1*" + ctl + "~")
    return d


CSV_SCHEMAS = ["demographics", "claims", "labs"]


def csv_extract(seeded: bool, rng: random.Random, schema: str, header: bool) -> Doc:
    """One row (with the header first when asked) of one extract schema."""
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    if schema == "demographics":
        if header:
            d.add("mrn,last_name,first_name,birth_date,sex,ssn,phone,email,street,city,state,zip,member_id,primary_dx,comment")
        comment = detail_sentence(d, p, rng, 1).replace('"', "'") if rng.random() < 0.3 else clean_sentence(p, rng)
        d.add(",".join([d.slot("MRN", text_of("MRN", p.mrn, 0)), d.slot("PERSON", p.name["last"], "LAST"),
                        d.slot("PERSON", p.name["first"], "FIRST"), d.slot("DOB", text_of("DOB", p.dob, rng.choice([0, 1]))),
                        p.sex, d.slot("SSN", text_of("SSN", p.ssn, 0)), d.slot("PHONE", text_of("PHONE", p.phone, 1)),
                        d.slot("EMAIL", text_of("EMAIL", p.email)), f"\"{d.slot('ADDRESS', text_of('ADDRESS', a, 1))}\"",
                        d.slot(None, a["city"], "CITY"), a["st"], d.slot(None, a["zip"], "ZIP"),
                        d.slot("MEMBER_ID", text_of("MEMBER_ID", p.member)), p.dx[0][0], f"\"{comment}\""]))
    elif schema == "claims":
        if header:
            d.add("claim_id,member_id,subscriber_id,policy_number,mbi,service_date,cpt,cpt_description,icd10,ndc,billed,allowed,paid,payer")
        c = p.cpt[0]
        allowed = round(c[2] * rng.uniform(0.6, 0.95), 2)
        d.add(",".join([f"CLM{rng.randint(100000, 999999)}", d.slot("MEMBER_ID", text_of("MEMBER_ID", p.member)),
                        d.slot("SUBSCRIBER_ID", text_of("SUBSCRIBER_ID", p.subscriber)),
                        d.slot("INSURANCE_ID", text_of("INSURANCE_ID", p.policy)), d.slot("HPBN", text_of("HPBN", p.hpbn)),
                        d.slot(None, p.date(0), "SDATE"), c[0], f"\"{c[1]}\"", p.dx[0][0], p.meds[0][2],
                        f"{c[2]:.2f}", f"{allowed:.2f}", f"{allowed * 0.8:.2f}", f"\"{p.payer[0]}\""]))
    else:
        if header:
            d.add("accession,mrn,patient_name,collected,loinc,test_name,value,unit,reference_range,flag,analyzer,patient_device_serial")
        for code, disp, unit, lo, hi, rr in p.labs[:2]:
            d.add(",".join([f"L{rng.randint(10, 26)}-{rng.randint(100000, 999999)}", d.slot("MRN", text_of("MRN", p.mrn, 1)),
                            f"\"{d.slot('PERSON', text_of('PERSON', p.name, 1), 'PERSON')}\"", d.slot(None, p.date(0), "SDATE"),
                            code, f"\"{disp}\"", _lab_value(rng, lo, hi), unit, f"\"{rr}\"", rng.choice(["", "H", "L"]),
                            f"\"{rng.choice(ANALYZERS)}\"", d.slot("DEVICE_SERIAL", text_of("DEVICE_SERIAL", p.serial))]))
    return d


def lab_report(seeded: bool, rng: random.Random) -> Doc:
    p, d = Patient(rng), Doc(seeded, rng)
    acc = f"L{rng.randint(10, 26)}-{rng.randint(100000, 999999)}"
    d.add(f"{FACILITY.upper()} - CLINICAL LABORATORY          CLIA 05D{rng.randint(1000000, 9999999)}",
          f"Patient: {d.slot('PERSON', text_of('PERSON', p.name, rng.choice([1, 2])), 'PERSON'):<32} "
          f"MRN: {d.slot('MRN', text_of('MRN', p.mrn, rng.choice([0, 1])))}",
          f"DOB: {d.slot('DOB', text_of('DOB', p.dob, 1)):<12} Sex: {p.sex}    Phone: {d.slot('PHONE', text_of('PHONE', p.phone, 0))}",
          f"Insurance member ID: {d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}",
          f"Collected: {d.slot(None, p.date(1), 'SDATE')} 07:42   Received: {d.slot(None, p.date(1), 'SDATE')} 08:15   Accession: {acc}",
          f"Ordering location: {p.clinic}",
          "",
          f"{'Test':<44}{'Result':<10}{'Units':<14}{'Reference':<12}{'LOINC':<8}")
    for code, disp, unit, lo, hi, rr in p.labs:
        v = _lab_value(rng, lo, hi)
        flag = rng.choice(["", "", "H", "L"])
        d.add(f"{disp.split(' [')[0][:43]:<44}{(v + ' ' + flag).strip():<10}{unit:<14}{rr:<12}{code:<8}")
    d.add("", f"Analyzer: {rng.choice(ANALYZERS)}",
          f"Patient device: {p.device}, serial {d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}",
          f"Comment: {detail_sentence(d, p, rng, 1)}", "Results verified electronically. ----", "")
    return d


def clinical_note(seeded: bool, rng: random.Random) -> Doc:
    """A free-text note embedded in a YAML block scalar or a JSON fixture string."""
    p, d = Patient(rng), Doc(seeded, rng)
    a = p.addr
    age = p.year - p.dob["y"]
    name = d.slot("PERSON", text_of("PERSON", p.name, rng.choice([0, 0, 1])), "PERSON")
    sents = [f"{name} is a {age}-year-old {'woman' if p.sex == 'F' else 'man'} with {p.dx[0][1].lower()} "
             f"and {p.dx[1][1].lower()} presenting to the {p.clinic} for follow-up.",
             f"DOB {d.slot('DOB', text_of('DOB', p.dob, rng.choice([0, 1, 2])))}; MRN {d.slot('MRN', text_of('MRN', p.mrn, rng.choice([0, 1])))}.",
             clean_sentence(p, rng),
             detail_sentence(d, p, rng, rng.choice([0, 1, 2])),
             f"Lives at {d.slot('ADDRESS', text_of('ADDRESS', a, rng.choice([0, 1])))}; best reached at "
             f"{d.slot('PHONE', text_of('PHONE', p.phone, rng.choice([0, 1, 2])))}.",
             clean_sentence(p, rng),
             f"Insurance: {p.payer[0]}, member {d.slot('MEMBER_ID', text_of('MEMBER_ID', p.member))}, "
             f"policy {d.slot('INSURANCE_ID', text_of('INSURANCE_ID', p.policy))}.",
             f"{p.device} interrogated today (serial {d.slot('DEVICE_SERIAL', text_of('DEVICE_SERIAL', p.serial))}); functioning normally.",
             f"Labs: {p.labs[0][1].split(' [')[0]} {_lab_value(rng, p.labs[0][3], p.labs[0][4])} {p.labs[0][2]} "
             f"(LOINC {p.labs[0][0]}); {p.labs[1][1].split(' [')[0]} {_lab_value(rng, p.labs[1][3], p.labs[1][4])} {p.labs[1][2]}.",
             f"Plan: continue {p.meds[0][1]}; {p.cpt[0][1].lower()} (CPT {p.cpt[0][0]}) ordered.",
             clean_sentence(p, rng)]
    if rng.random() < 0.5:
        d.add(f"- note_id: note-{rng.randint(1, 99999):05d}", "  note_type: progress_note", "  text: |")
        for s in sents:
            d.add(f"    {s}")
    else:
        # One fixture per line, the note's text as one JSON string: what a JSON fixture of notes holds.
        d.add(json.dumps({"note_id": f"note-{rng.randint(1, 99999):05d}", "note_type": "progress_note",
                          "text": "\n".join(sents)}, ensure_ascii=False) + ",")
    return d


FORMATS = {
    "yaml_fixture": (yaml_fixture, "fixtures/patients/patients_{i:02d}.yaml"),
    "fhir": (fhir_bundle, "fixtures/fhir/bundle_{i:02d}.json"),
    "hl7": (hl7_message, "tests/data/hl7/messages_{i:02d}.hl7"),
    "ccda": (ccda_document, "tests/data/ccda/ccd_{i:02d}.xml"),
    "x12": (x12_claim, "tests/data/x12/claims_{i:02d}.x12"),
    "csv": (None, "fixtures/extracts/{schema}_{i:02d}.csv"),
    "lab": (lab_report, "fixtures/lab/report_{i:02d}.txt"),
    "notes": (clinical_note, "fixtures/notes/notes_{i:02d}.yaml"),
}


def build_file(dtype: str, count: int, i: int, rng_seed: float) -> tuple[dict, dict]:
    """One file of ``count`` lines, clean and seeded, built from the same draws."""
    variants = []
    schema = CSV_SCHEMAS[i % 3]
    for seeded in (False, True):
        rng = random.Random(rng_seed)
        lines: list[str] = []
        seeds: list[dict] = []
        first = True
        while len(lines) < count:
            if dtype == "csv":
                d = csv_extract(seeded, rng, schema, first)
            else:
                d = FORMATS[dtype][0](seeded, rng)
            first = False
            got, got_seeds = d.finish()
            for s in got_seeds:
                for sp in s["spans"]:
                    sp["line"] += len(lines)
            lines.extend(got)
            seeds.extend(got_seeds)
        lines = lines[:count]
        # A seed cut by truncation is dropped whole: its text never reached the export.
        seeds = [s for s in seeds if all(sp["line"] < count for sp in s["spans"])]
        variants.append((lines, seeds))
    (clean_lines, _), (seeded_lines, seeds) = variants
    assert len(clean_lines) == len(seeded_lines)
    path = FORMATS[dtype][1].format(i=i, schema=schema)
    return ({"path": path, "lang": dtype, "lines": clean_lines}, {"path": path, "lang": dtype, "lines": seeded_lines, "seeds": seeds})


__all__ = ["TYPES", "FORMATS", "build_file", "new_value", "text_of", "FIRST", "LAST", "CITIES", "MAILDOM", "MONTHS"]
