"""Compile the same allocation function the game uses before starting a vote."""
import subprocess
import tempfile
import unittest
from pathlib import Path


class Allocation(unittest.TestCase):
    def test_exact_and_reject_overassignment(self):
        engine = Path(__file__).resolve().parents[1]
        with tempfile.TemporaryDirectory(dir=engine) as folder:
            program = Path(folder) / "check.exe"
            subprocess.run(["rustc", "-", "-o", str(program)], cwd=engine, check=True,
                           text=True, input=r'''
#[path="src/game/unassigned.rs"] mod check;
fn main() {
    let mut args = std::env::args();
    let _executable = args.next();
    let input: Vec<i32> = args.map(|s| s.parse().unwrap()).collect();
    if !input.is_empty() {
        if check::unassigned(&input) != 0 { std::process::exit(2); }
        return;
    }
    assert_eq!(check::unassigned(&[]), 10);
    for a in 0..=10 {
        for b in 0..=10 {
            for c in 0..=10 {
                let left = check::unassigned(&[a,0,b,0,c,0]);
                assert_eq!(left + a + b + c, 10);
                assert_eq!(left == 0, a + b + c == 10);
            }
        }
    }
    assert!(check::unassigned(&[6, 2, 3]) < 0);
    assert_eq!(check::unassigned(&[10; 6]), -50);
}
''')
            subprocess.run([str(program)], check=True)
            subprocess.run([str(program), "6", "2", "2"], check=True)
            for counts in (("6", "2", "3"), ("6", "2", "1")):
                with self.assertRaises(subprocess.CalledProcessError) as error:
                    subprocess.run([str(program), *counts], check=True)
                self.assertEqual(error.exception.returncode, 2)
