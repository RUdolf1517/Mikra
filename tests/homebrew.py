import base64
import hashlib
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "packaging"))
from update_homebrew import publish, update

OLD = 'class Mikra < Formula\n  url "old"\n  version "0.5.2"\n  sha256 "old"\n  def install\n  end\nend\n'


class FormulaTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dist = Path(tmp.name)
        self.name = "mikra-v0.6.0-macos-arm64.tar.gz"
        (self.dist / self.name).write_bytes(b"fixture")
        self.digest = hashlib.sha256(b"fixture").hexdigest()
        (self.dist / "SHA256SUMS").write_text(f"{self.digest}  {self.name}\n")

    def test_release_and_retry(self):
        with patch("subprocess.check_output") as get, patch("subprocess.run") as put:
            get.return_value = json.dumps({"content": base64.b64encode(OLD.encode()).decode(),
                                           "sha": "previous"})
            publish("v0.6.0", self.dist)
            payload = json.loads(put.call_args.kwargs["input"])
            self.assertEqual(payload["sha"], "previous")
            result = base64.b64decode(payload["content"]).decode()
            self.assertIn(f"/download/v0.6.0/{self.name}", result)
            self.assertIn('version "0.6.0"', result)
            self.assertIn(self.digest, result)
            self.assertIn("def install", result)
            self.assertEqual(update(result, "v0.6.0", self.dist), result)
            newer = OLD.replace("0.5.2", "0.10.0")
            self.assertEqual(update(newer, "v0.6.0", self.dist), newer)

    def test_preview_never_writes(self):
        with patch("subprocess.check_output") as get, patch("subprocess.run") as put, patch("builtins.print") as output:
            get.return_value = json.dumps({"content": base64.b64encode(OLD.encode()).decode()})
            publish("v0.6.0", self.dist, dry_run=True)
            self.assertIn(self.digest, output.call_args.args[0])
            put.assert_not_called()

    def test_rejects_bad_inputs(self):
        for formula, tag in [(OLD, "v../bad"), (OLD + OLD, "v0.6.0")]:
            with self.assertRaises(ValueError):
                update(formula, tag, self.dist)
        (self.dist / self.name).write_bytes(b"wrong")
        with self.assertRaises(ValueError):
            update(OLD, "v0.6.0", self.dist)


if __name__ == "__main__":
    unittest.main()
