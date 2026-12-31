# llmlint: ignore-file[e2e_not_mocked] The adapter under test is the real one. Its tests start it dozens of times, and the real libraries and model take nine seconds of processor time to load each time; stanford.rs drives the same adapter with them.
"""The part of torch the stanford adapter calls: a number of threads each thread sets for itself."""
import threading

_threads = threading.local()


def set_num_threads(count):
    _threads.count = count


def get_num_threads():
    return getattr(_threads, "count", None)
