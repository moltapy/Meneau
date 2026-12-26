"""Cadence qualification must fail closed on partial or ineligible runs."""
import unittest

from route_e_acceptance import cadence, phase4_entry


class Cadence(unittest.TestCase):
    adapter = "Test Adapter Dx12 DiscreteGpu"

    def sample(self, hz=120000, p99=8330, count=2, calls=0):
        lines = [f"Adapter {self.adapter}"]
        for n in range(1, count+1):
            lines.extend([f"Window {n} refresh Some({hz}) mHz",
                          f"Window {n} samples 240 P50 2000 P95 4000 P99 {p99} max 9000 us, "
                          f"steady view calls {calls}, prepares 1"])
        return "\n".join(lines)

    def test_reference_match_required(self):
        self.assertFalse(cadence(self.sample(), None)["qualified_display_run"])
        self.assertFalse(cadence(self.sample(), "Other")["qualified_display_run"])
        self.assertTrue(cadence(self.sample(), self.adapter)["qualified_display_run"])

    def test_missing_window_or_slow_display(self):
        for log in (self.sample(hz=60000), self.sample(count=1), ""):
            self.assertFalse(cadence(log, self.adapter)["qualified_display_run"])

    def test_use_last_reported_rate_even_if_unknown(self):
        log = self.sample(hz=200000) + "\nWindow 2 refresh Some(144000) mHz"
        self.assertEqual(cadence(log, self.adapter)["windows"]["2"]["refresh_millihertz"], 144000)
        for value in ("Some(60000)", "None"):
            moved = log + f"\nWindow 2 refresh {value} mHz"
            self.assertFalse(cadence(moved, self.adapter)["qualified_display_run"])

    def test_p99_and_projection_independent(self):
        self.assertTrue(cadence(self.sample(), self.adapter)["within_budget"])
        self.assertFalse(cadence(self.sample(p99=8331), self.adapter)["within_budget"])
        self.assertFalse(cadence(self.sample(calls=1), self.adapter)["zero_projection"])

    def test_development_exception_only_defers_check_twelve(self):
        checks = {str(i): True for i in range(1, 13)}
        self.assertEqual(phase4_entry(checks), "PASS")
        for i in range(1, 13):
            failed = dict(checks, **{str(i): False})
            self.assertEqual(phase4_entry(failed), "CONDITIONAL" if i == 12 else "BLOCKED")
            del failed[str(i)]
            self.assertEqual(phase4_entry(failed), "BLOCKED")
        self.assertEqual(phase4_entry(dict(checks, **{"12": None})), "BLOCKED")
