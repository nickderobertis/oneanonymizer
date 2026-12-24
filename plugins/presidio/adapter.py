"""oneanonymizer protocol v1 adapter for presidio-analyzer with no trained model.

The engine tokenizes with `spacy.blank("en")`, so context words work and no NER runs.
Findings are filtered by a per-label policy whose defaults are below; a workflow step
replaces any label's rule through `with: {policy: {LABEL: {...}}}`.
"""
import json
import os
import re
import sys
from pathlib import Path

NAME, VERSION = "presidio", "1.0.3"
# The public suffix list, one suffix a line, which `seed_tld.py` stores at install.
SUFFIX_LIST = Path(sys.prefix) / "public_suffix_list.txt"
# Presidio entity -> the label this plugin reports it under.
LABELS = {
    "EMAIL_ADDRESS": "EMAIL",
    "US_SSN": "SSN",
    "MEDICAL_RECORD_NUMBER": "MRN",
    "PHONE_NUMBER": "PHONE",
    "DATE_TIME": "DATE",
    "US_STREET_ADDRESS": "ADDRESS",
}
# Every entity the engine is asked for; those without a label are dropped after analysis.
ENTITIES = [
    "PERSON", "DATE_TIME", "PHONE_NUMBER", "EMAIL_ADDRESS", "US_SSN", "LOCATION",
    "MEDICAL_RECORD_NUMBER", "US_STREET_ADDRESS", "US_DRIVER_LICENSE", "US_BANK_NUMBER",
    "US_PASSPORT", "US_ITIN", "NRP", "IP_ADDRESS", "URL", "CREDIT_CARD", "IBAN_CODE",
]
# label -> minimum score, the recognizers allowed to produce it, and the allow-list switch.
DEFAULT_POLICY = {
    "EMAIL": {"min": 0.5, "allow_list": True},
    # Every SSN shape Presidio validates, bare nine digits included.
    "SSN": {"min": 0.05},
    # An MRN-prefixed number scores 0.85; bare digits pass only beside a context word.
    "MRN": {"min": 0.4},
    # The strict NANP shape scores 0.7; any other phone passes only beside a context word.
    "PHONE": {"min": 0.7},
    # A date passes only beside a birth word.
    "DATE": {"min": 0.95, "recognizers": ["DateRecognizer", "LongDateRecognizer"]},
    "ADDRESS": {"min": 0.6},
}
RULE_KEYS = {"min", "recognizers", "allow_list"}
# RFC 2606 / RFC 6761 reserved names and automated senders: never a person's address.
EMAIL_ALLOW = re.compile(
    r"(?i)(@(?:[\w-]+\.)*(?:example|test|invalid|localhost)$|@(?:[\w-]+\.)*example\.(?:com|net|org)$"
    r"|^(?:no-?reply|noreply\+?[\w.-]*)@|@users\.noreply\.github\.com$)"
)

# Words that stand before a person's title or a saint's name and end no street's name.
BEFORE_TITLE = (r"(?:with|for|and|or|by|to|at|from|see|sees|seeing|saw|is|are|was|as|on|in|of|the|your|our|my|his|her|their"
                r"|if|when|while|until|after|before|than|but|then|ask|tell|meet|today|tomorrow|ago|doctor|patients?"
                r"|openings?|appointments?|slots?|visits?|calls?|minutes?|hours?|days?|weeks?|months?|years?)")
# Presidio compiles patterns case-insensitively, so lowercase addresses match. A `Dr` is
# Drive unless one of the words above makes it a title: case cannot tell, since
# `12 fernhollow Dr. Springfield` is an address and `3 openings Dr. Ito` is none.
STREET_ADDRESS = (
    r"\b\d{1,5}(?!\s+[ap]\.?m\b)\s+"
    rf"(?:(?!{BEFORE_TITLE}\s+(?:Dr|St)\b)[A-Z][a-z]+\s+){{1,3}}"
    r"(?:Rd|Road|St|Street|Ave|Avenue|Blvd|Boulevard|Lane|Ln|Drive|Dr|Court|Ct|Way|Pl|Place|Terrace|Pkwy)\b\.?"
)


def customize(registry):
    """Record numbers, US street addresses, birth-date context, strict NANP and X12 phones."""
    from presidio_analyzer import Pattern, PatternRecognizer
    from presidio_analyzer.predefined_recognizers import DateRecognizer

    registry.remove_recognizer("DateRecognizer")
    registry.add_recognizer(DateRecognizer(context=["dob", "birth", "born"]))
    months = r"(?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Sept|Oct|Nov|Dec)[a-z]*\.?"
    registry.add_recognizer(PatternRecognizer(
        supported_entity="DATE_TIME", name="LongDateRecognizer",
        patterns=[Pattern("month-d-yyyy", rf"(?i)\b{months} \d{{1,2}}, \d{{4}}\b", 0.6)],
        context=["dob", "birth", "born"]))
    registry.add_recognizer(PatternRecognizer(
        supported_entity="MEDICAL_RECORD_NUMBER", name="MrnRecognizer",
        patterns=[Pattern("mrn-prefixed", r"\bMRN[-:#\s]*\d{6,10}\b", 0.85),
                  Pattern("bare-digits", r"\b\d{7,10}\b", 0.05)],
        context=["mrn", "medical", "chart", "patient"]))
    registry.add_recognizer(PatternRecognizer(
        supported_entity="US_STREET_ADDRESS", name="StreetAddressRecognizer",
        patterns=[Pattern("street", STREET_ADDRESS, 0.6)],
        context=["address", "street", "home", "lives", "resides"]))
    registry.add_recognizer(PatternRecognizer(
        supported_entity="PHONE_NUMBER", name="NanpStrictRecognizer",
        patterns=[Pattern("nanp", r"(?<!\w)(?<!\d\.)(?:\+1[ .-]?)?(?:\([2-9]\d{2}\) ?|[2-9]\d{2}[ .-])[2-9]\d{2}[ .-]\d{4}(?!\w|\.\d)", 0.7)],
        context=["phone", "tel", "mobile", "cell", "fax"]))
    # X12 writes a phone as ten bare digits behind the PER segment's TE (telephone) qualifier.
    registry.add_recognizer(PatternRecognizer(
        supported_entity="PHONE_NUMBER", name="X12TelephoneRecognizer",
        patterns=[Pattern("x12-per-te", r"(?<=\*TE\*)[2-9]\d{2}[2-9]\d{6}(?!\d)", 0.7)]))


def use_stored_suffix_list():
    """Have tldextract, once imported, read the stored list and nothing else.

    Its disk cache takes a lock file on every lookup, which a read-only install refuses, so
    the cache is off. Without the list tldextract would quietly use an older bundled one.
    """
    if not SUFFIX_LIST.is_file():
        raise ValueError(f"the public suffix list {SUFFIX_LIST} is missing; reinstall the plugin")
    os.environ["TLDEXTRACT_CACHE"] = ""
    os.environ["TLDEXTRACT_PUBLIC_SUFFIX_LIST_URLS"] = str(SUFFIX_LIST)


def build_engine():
    use_stored_suffix_list()
    import spacy
    from presidio_analyzer import AnalyzerEngine, RecognizerRegistry
    from presidio_analyzer.nlp_engine import NlpArtifacts, NlpEngine

    blank = spacy.blank("en")

    class TokensOnly(NlpEngine):
        max_length = blank.max_length
        def load(self): ...
        def is_loaded(self): return True
        def process_text(self, text, language):
            doc = blank(text)
            return NlpArtifacts(entities=[], tokens=doc, tokens_indices=[t.idx for t in doc],
                                lemmas=[t.lower_ for t in doc], nlp_engine=self, language=language)
        def process_batch(self, texts, language, batch_size=1, n_process=1, **kw):
            for text in texts:
                yield text, self.process_text(text, language)
        def is_stopword(self, word, language): return blank.vocab[word].is_stop
        def is_punct(self, word, language): return bool(blank.vocab[word].is_punct)
        def get_supported_entities(self): return []
        def get_supported_languages(self): return ["en"]

    registry = RecognizerRegistry(supported_languages=["en"])
    registry.load_predefined_recognizers(languages=["en"])
    registry.remove_recognizer("SpacyRecognizer")  # wraps a trained model's NER; none is loaded
    engine = AnalyzerEngine(registry=registry, nlp_engine=TokensOnly(), supported_languages=["en"])
    customize(engine.registry)
    return engine


def resolve_policy(settings, known_recognizers):
    """The default policy with each label rule a step supplied replacing its default."""
    unknown = set(settings) - {"policy"}
    if unknown:
        raise ValueError(f"unknown presidio setting(s): {sorted(unknown)}; the one setting is policy")
    policy = dict(DEFAULT_POLICY)
    overrides = settings.get("policy", {})
    if not isinstance(overrides, dict):
        raise ValueError("presidio policy must map a label to its rule")
    for label, rule in overrides.items():
        if label not in DEFAULT_POLICY:
            raise ValueError(f"unknown presidio label {label}; labels are {sorted(DEFAULT_POLICY)}")
        if not isinstance(rule, dict) or set(rule) - RULE_KEYS:
            raise ValueError(f"presidio policy for {label} takes only {sorted(RULE_KEYS)}")
        minimum = rule.get("min")
        if isinstance(minimum, bool) or not isinstance(minimum, (int, float)) or not 0 <= minimum <= 1:
            raise ValueError(f"presidio policy for {label} needs min, a score from 0 to 1")
        recognizers = rule.get("recognizers", [])
        if not isinstance(recognizers, list) or not all(name in known_recognizers for name in recognizers):
            raise ValueError(f"presidio policy for {label} takes recognizers as a list of names among {sorted(known_recognizers)}")
        if not isinstance(rule.get("allow_list", False), bool):
            raise ValueError(f"presidio policy for {label} takes allow_list as true or false")
        policy[label] = rule
    return policy


def keep(label, score, recognizer, text, policy):
    rule = policy[label]
    if score < rule["min"]:
        return False
    if rule.get("recognizers") and recognizer not in rule["recognizers"]:
        return False
    if rule.get("allow_list") and label == "EMAIL":
        return not EMAIL_ALLOW.search(text.split("=")[-1].strip("<>\"' "))
    return True


def pieces(text, limit, overlap=1024):
    """Bound spaCy's input, retaining context across whitespace-aligned windows.

    A token longer than a window must be split to keep making progress.
    """
    start = 0
    while start < len(text):
        end = min(start + limit, len(text))
        if end < len(text):
            for boundary in range(end, max(start, end - overlap), -1):
                if text[boundary - 1].isspace():
                    end = boundary
                    break
        yield start, text[start:end]
        if end == len(text):
            break
        following = max(start + 1, end - overlap)
        for boundary in range(following, max(start, following - overlap), -1):
            if text[boundary - 1].isspace():
                following = boundary
                break
        start = following


def detect(engine, text, policy):
    limit = engine.nlp_engine.max_length
    if len(text) <= limit:
        return detect_piece(engine, text, policy)
    findings = {}
    for offset, piece in pieces(text, limit - 1):
        for finding in detect_piece(engine, piece, policy):
            finding["start"] += offset
            finding["end"] += offset
            key = (finding["start"], finding["end"], finding["label"])
            previous = findings.get(key)
            if previous is None or finding["score"] > previous["score"]:
                findings[key] = finding
    return list(findings.values())


def detect_piece(engine, text, policy):
    findings = []
    for result in engine.analyze(text=text, language="en", entities=ENTITIES):
        label = LABELS.get(result.entity_type)
        if label is None or not 0 <= result.start < result.end <= len(text):
            continue
        recognizer = (result.recognition_metadata or {}).get("recognizer_name", "")
        score = min(1.0, max(0.0, float(result.score)))
        if keep(label, score, recognizer, text[result.start:result.end], policy):
            findings.append({"start": result.start, "end": result.end, "label": label, "score": score})
    return findings


def read_request(line):
    """One protocol v1 request, refused unless it has the shape the core sends."""
    try:
        request = json.loads(line)
    except ValueError:
        raise ValueError("a request line is not JSON") from None
    if not isinstance(request, dict) or request.get("op") not in ("hello", "detect", "shutdown"):
        raise ValueError("a request names no operation of protocol 1 (hello, detect, shutdown)")
    offered = request.get("protocols")
    if request["op"] == "hello" and not (isinstance(offered, list) and any(type(p) is int and p == 1 for p in offered)):
        raise ValueError("the core offers no protocol this plugin speaks; it speaks protocol 1")
    protocol = request.get("protocol")
    if request["op"] == "detect" and not (
            type(protocol) is int and protocol == 1 and isinstance(request.get("id"), str)
            and isinstance(request.get("text"), str) and isinstance(request.get("settings"), dict)):
        raise ValueError("a detect request needs protocol 1, a string id, a string text and a settings object")
    return request


def main():
    engine = None
    for line in sys.stdin:
        request = read_request(line)
        if request["op"] == "hello":
            response = {"protocol": 1, "name": NAME, "version": VERSION, "labels": list(LABELS.values())}
        elif request["op"] == "shutdown":
            break
        else:
            engine = engine or build_engine()
            policy = resolve_policy(request["settings"], {r.name for r in engine.registry.recognizers})
            response = {"id": request["id"], "findings": detect(engine, request["text"], policy)}
        print(json.dumps(response), flush=True)


if __name__ == "__main__":
    try:
        main()
    except ValueError as error:
        sys.exit(f"presidio: {error}")
