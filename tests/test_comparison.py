"""M5-006: the comparison page keeps its own promises.

S1: every figure has a reference, and the reference leads somewhere.
S2: each decision tree ends every path, and each stated case, at one leaf with a reference.
S3: a cell for something not run says so, carries no measured figure, and no leaf treats it as measured.
"""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "docs"
PAGE = (DOCS / "COMPARISON.md").read_text()
DEFINITION = re.compile(r"^\[((?:run|vendor): [^\]]+)\]: (\S+)$", re.M)
DEFINITIONS = dict(DEFINITION.findall(PAGE))
REFERENCE = re.compile(r"\[((?:run|vendor): [^\]]+)\]")
NOT_DONE = ("Not run", "Not built")


def tables(text):
    """Each table as (header cells, data rows of cells)."""
    out, current = [], []
    for line in text.splitlines() + [""]:
        if line.startswith("|"):
            current.append([cell.strip() for cell in line.strip().strip("|").split("|")])
        elif current:
            out.append((current[0], current[2:]))
            current = []
    return out


def without_references(cell):
    return REFERENCE.sub("", cell)


def tree(name):
    """(questions, leaves, edges) of a Mermaid flowchart written one edge a line."""
    text = (DOCS / "decision-trees" / name).read_text()
    questions = dict(re.findall(r'(\w+)\{"([^"]+)"\}', text))
    leaves = dict(re.findall(r'(\w+)\["([^"]+)"\]', text))
    edges = {}
    for start, label, end in re.findall(r"^\s*(\w+)\s*-->\|([^|]+)\|\s*(\w+)", text, re.M):
        edges.setdefault(start, {})[label] = end
    return text, questions, leaves, edges


class References(unittest.TestCase):
    def test_every_reference_used_is_defined_and_every_definition_is_used(self):
        used = set(REFERENCE.findall(DEFINITION.sub("", PAGE)))
        self.assertEqual(used, set(DEFINITIONS))

    def test_a_run_reference_is_a_saved_file_and_a_vendor_reference_is_a_web_page(self):
        for label, target in DEFINITIONS.items():
            if label.startswith("run:"):
                self.assertTrue(target.startswith("evidence/"), label)
                self.assertTrue((DOCS / target).is_file(), f"{label} leads to {target}, which is not there")
            else:
                self.assertTrue(target.startswith("https://"), label)

    def test_every_figure_in_a_table_has_a_reference_beside_it(self):
        checked = 0
        for header, rows in tables(PAGE):
            if header[0] in ("Leaf", "Case", "What"):
                continue
            for row in rows:
                for cell in row[1:]:
                    # A decision number such as D-22 is not a figure.
                    bare = re.sub(r"\bD-\d+\b|\bM5-\d+\b|\bv2\b", "", without_references(cell))
                    if re.search(r"\d", bare):
                        checked += 1
                        self.assertTrue(REFERENCE.search(cell), f"a figure with no reference: {cell}")
        self.assertGreater(checked, 30)

    def test_a_figure_from_the_page_is_in_the_file_its_reference_leads_to(self):
        # Spot checks that a reference is not merely present: these exact figures must be in the saved file.
        for target, figures in {
            "evidence/M5-002.md": ["1.3 seconds", "2.1", "16 successful transactions", "98 successful signatures"],
            "evidence/M5-005.md": ["1.9", "19 swaps", "80", "29 |"],
            "evidence/M5-007.md": ["542", "2.2", "476070814 to 476071132", "193 successful signatures"],
            "evidence/M5-002-helius-key-probe.txt": ["Unsupported plan type"],
            "evidence/M5-002-stream-and-dex-evaluation.md": ["| 9.1 | 40% |", "| 29.4 | 25% |"],
            "evidence/M5-006-sizes.txt": ["212 indexer/src/yellowstone.rs", "273 indexer/src/websocket.rs", "5 + 34"],
        }.items():
            saved = (DOCS / target).read_text()
            for figure in figures:
                self.assertIn(figure, saved, f"{figure!r} is not in {target}")


class NotRun(unittest.TestCase):
    def test_a_column_that_was_not_run_or_built_says_so_in_every_cell_and_claims_no_measurement(self):
        header, rows = tables(PAGE)[0]
        for name in ("Yellowstone gRPC, mainnet", "Helius webhooks"):
            column = header.index(name)
            for row in rows:
                cell = row[column]
                self.assertTrue(cell.lstrip("*").startswith(NOT_DONE), f"{name} / {row[0]}: {cell}")
                # Refused by the key is a measured fact about the key, and the one run reference allowed.
                runs = [r for r in REFERENCE.findall(cell) if r.startswith("run:")]
                self.assertLessEqual(set(runs), {"run: key probe"}, f"{name} / {row[0]}")
        # The status row gives the reason.
        self.assertIn("refused", rows[0][header.index("Yellowstone gRPC, mainnet")])
        self.assertIn("public HTTPS address", rows[0][header.index("Helius webhooks")])

    def test_what_was_not_run_is_listed_with_a_reason(self):
        header, rows = next(t for t in tables(PAGE) if t[0][0] == "What")
        self.assertGreaterEqual(len(rows), 6)
        for what, why in rows:
            self.assertTrue(why.strip(), what)


class Trees(unittest.TestCase):
    def check(self, name, start):
        text, questions, leaves, edges = tree(name)
        # The page shows the file itself, not a copy that can drift.
        self.assertIn("```mermaid\n" + text.rstrip("\n") + "\n```", PAGE)
        self.assertEqual(set(edges), set(questions), "every question has answers, and only questions do")
        for question, options in edges.items():
            self.assertGreaterEqual(len(options), 2, question)
            for end in options.values():
                self.assertIn(end, set(questions) | set(leaves))
        # Every path ends at a leaf, with no way round in a circle.
        reached = set()

        def follow(node, seen):
            self.assertNotIn(node, seen, "a circle")
            if node in leaves:
                reached.add(node)
                return
            for end in edges[node].values():
                follow(end, seen | {node})

        follow(start, set())
        self.assertEqual(reached, set(leaves), "a leaf nothing leads to")
        # Each leaf is in the page's table with what it rests on.
        header, rows = next(t for t in tables(PAGE) if t[0][0] == "Leaf" and t[1][0][0] in leaves)
        self.assertEqual([row[0] for row in rows], sorted(leaves))
        for leaf, choice, rests_on in rows:
            self.assertTrue(choice)
            self.assertTrue(REFERENCE.search(rests_on), f"{leaf} rests on nothing")
            measured = rests_on.startswith("Measured")
            runs = [r for r in REFERENCE.findall(rests_on) if r.startswith("run:")]
            if measured:
                self.assertTrue(runs, f"{leaf} says measured and cites no run")
                self.assertNotIn("Not run", leaves[leaf])
            if "Not run" in leaves[leaf] or "not built" in leaves[leaf].lower():
                self.assertFalse(measured, f"{leaf} rests on something not run as if it were measured")
        return leaves, edges

    def test_the_stream_source_tree(self):
        leaves, edges = self.check("stream-source.mmd", "Q1")
        # The stated cases.
        no_budget = [("Q1", "mainnet"), ("Q2", "no"), ("Q3", "yes"), ("Q4", "yes")]
        cannot_miss = [("Q1", "mainnet"), ("Q2", "yes")]
        awkward = [("Q1", "mainnet"), ("Q2", "no"), ("Q3", "yes"), ("Q4", "no")]
        for case, leaf in ((no_budget, "L4"), (cannot_miss, "L2"), (awkward, "L5")):
            node = "Q1"
            for question, answer in case:
                self.assertEqual(node, question)
                node = edges[node][answer]
            self.assertEqual(node, leaf)
        # The paid mainnet leaf is documented, not measured, and says so.
        self.assertIn("Not run on mainnet", leaves["L2"])

    def test_the_program_tree(self):
        leaves, edges = self.check("dex-program.mmd", "P1")
        needs_mints = [("P1", "whole transactions"), ("P2", "the instruction's accounts will do"), ("P3", "Meteora's")]
        node = "P1"
        for question, answer in needs_mints:
            self.assertEqual(node, question)
            node = edges[node][answer]
        self.assertEqual(node, "M3")
        self.assertEqual(edges["P1"]["logs only"], "M1")

    def test_the_cases_table_names_the_leaves_the_trees_reach(self):
        header, rows = next(t for t in tables(PAGE) if t[0][0] == "Case")
        self.assertEqual(len(rows), 3)
        self.assertTrue(rows[0][1].startswith("L4") and rows[0][2].startswith("M1"))
        self.assertTrue(rows[1][1].startswith("L2") and "not run" in rows[1][1])
        self.assertTrue(rows[2][2].startswith("M3"))


if __name__ == "__main__":
    unittest.main()
