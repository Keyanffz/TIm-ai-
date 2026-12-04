import unittest

from tim_ai import vaultcheck
from tests.helpers import Base


class VaultCheckTests(Base):
    def make(self):
        v = self.vault
        (v / "Templates").mkdir()
        (v / "Templates" / "Proyek.md").write_text("---\nproject: x\n---\n")
        (v / "Home.md").write_text(f"---\nproject: umum\ntype: home\nupdated: 2026-11-30\n---\n\n| [[Projects/Demo/Demo|Demo]] | active | uji |\nLihat [[Templates/Proyek|Proyek]].\n")
        main = v / "Projects" / "Demo" / "Demo.md"
        main.write_text(f"---\nname: Demo\nstatus: active\ncode_paths:\n  - {self.repo}\nstack:\n  - Python\ncreated: 2026-11-30\nproject: Demo\ntype: utama\nupdated: 2026-11-30\n---\n\n## Kalau butuh X, baca Y\n\n| a | [[Projects/Demo/Demo - Fitur|Fitur]] |\n| b | [[Projects/Demo/Log/Demo - Log 2026-11|Log]] |\n")
        (v / "Projects" / "Demo" / "Demo - Fitur.md").write_text("---\nproject: Demo\ntype: fitur\nupdated: 2026-11-30\n---\n\n# Fitur\n")
        (v / "Projects" / "Demo" / "Log").mkdir()
        (v / "Projects" / "Demo" / "Log" / "Demo - Log 2026-11.md").write_text("---\nproject: Demo\ntype: log\nupdated: 2026-11-30\n---\n\n- 2026-11-30: a\n")
        return main

    def test_valid_vault_has_no_errors(self):
        self.make()
        self.assertEqual(vaultcheck.check(self.vault), ([], []))

    def test_detects_defects(self):
        main = self.make()
        (self.vault / "Projects" / "Demo" / "Demo - Fitur.md").write_text("---\nproject: Demo\ntype: aneh\nupdated: kemarin\n---\n\n[[tidak ada]]\n")
        (self.vault / "Projects" / "Demo" / "Demo - Masalah.md").write_text("---\nproject: Demo\ntype: masalah\nupdated: 2026-11-30\n---\n")
        main.write_text(main.read_text().replace(str(self.repo), "/tidak/ada/repo").replace("status: active", "status: aktif"))
        (self.vault / "Home.md").write_text((self.vault / "Home.md").read_text().replace("active", "paused"))
        err, warn = vaultcheck.check(self.vault)
        joined = "\n".join(err)
        for needle in ("type 'aneh'", "updated harus", "link rusak [[tidak ada]]", "status harus", "bukan root git", "status Demo beda"):
            self.assertIn(needle, joined)
        self.assertTrue(any("Demo - Masalah.md: tidak ada di tabel" in w for w in warn))

    def test_missing_main_note_and_bad_log_name(self):
        self.make()
        (self.vault / "Projects" / "Kosong").mkdir()
        (self.vault / "Projects" / "Demo" / "Log" / "salah.md").write_text("---\nproject: Demo\ntype: log\nupdated: 2026-11-30\n---\n")
        err, _ = vaultcheck.check(self.vault)
        self.assertTrue(any("Kosong.md tidak ada" in e for e in err))
        self.assertTrue(any("nama log harus" in e for e in err))


if __name__ == "__main__":
    unittest.main()
