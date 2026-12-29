"""Compile the same Rust module as the engine and exercise its documented domain."""
from pathlib import Path
import subprocess
import tempfile
import unittest


class Contracts(unittest.TestCase):
    def test_domain_and_negative(self):
        engine = Path(__file__).resolve().parents[1]
        target = engine / "target"
        target.mkdir(exist_ok=True)
        with tempfile.TemporaryDirectory(dir=target) as scratch:
            program = Path(scratch) / "check.exe"
            subprocess.run(["rustc", "-", "-o", str(program)], input=r'''
#[path="src/math.rs"] mod math;
fn main() {
    for contract in 6..=10 {
        for won in 0..=10 {
            let missing = math::deficit(contract, won);
            assert_eq!(missing, (won..contract).count() as i32);
            assert_eq!(missing == 0, won >= contract);
        }
    }
    if std::env::args().len() > 1 {
        assert_eq!(math::deficit(7, 6), 0, "missing trick ignored");
    }
}
''', cwd=engine, text=True, check=True)
            subprocess.run([str(program.resolve())], check=True)
            with self.assertRaises(subprocess.CalledProcessError) as error:
                subprocess.run([str(program.resolve()), "invalid"], check=True, capture_output=True)
            self.assertIn(b"missing trick ignored", error.exception.stderr)
