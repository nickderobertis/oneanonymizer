"""The part of torch the stanford adapter calls: a number of threads each thread sets for itself."""
import threading

_threads = threading.local()


def set_num_threads(count):
    _threads.count = count


def get_num_threads():
    return getattr(_threads, "count", None)
