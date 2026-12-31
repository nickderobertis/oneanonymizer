# llmlint: ignore-file[e2e_not_mocked] The adapter under test is the real one. Its tests start it dozens of times, and the real libraries and model take nine seconds of processor time to load each time; stanford.rs drives the same adapter with them.
class logging:
    @staticmethod
    def disable_progress_bar():
        pass
