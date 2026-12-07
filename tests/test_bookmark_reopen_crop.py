"""Pure tests for the exact compact bookmark Cancel optical witness."""

from pathlib import Path
import runpy
import unittest


PROBE = runpy.run_path(str(Path(__file__).resolve().parents[1]
                           / "scripts/linux-bookmark-reopen-probe.py"))
CROP = PROBE["cancel_crop"]
OBSERVE = PROBE["observed_control"]
HEADER = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n"


def tsv(words, block=1, top=11, shift=0):
    sizes = (48, 88, 57)
    positions = (150, 206, 302)
    return "".join(f"5\t1\t{block}\t1\t1\t{i}\t{x + shift}\t{top}\t{w}\t18\t99\t{word}\n"
                   for i, (word, x, w) in enumerate(zip(words, positions, sizes), 1))


class CancelCropTests(unittest.TestCase):
    def setUp(self):
        self.region = [[0xffffff] * 320 for _ in range(257)]
        self.anchor = (160, 230)
        for y in range(197, 206):
            for x in (121, 126, 138, 145, 188, 194):
                self.region[y][x] = 0x252138

    def witness(self, response):
        def read(rows, segmentation):
            self.assertEqual((len(rows), len(rows[0]), segmentation), (21, 256, 7))
            return HEADER + response
        return CROP(self.region, self.anchor, read)

    def test_exact_full_label_in_proven_sibling(self):
        reason, location, ink = self.witness(tsv(("Cancel", "bookmark", "review")))
        self.assertEqual((reason, location, ink), ("exact", (159, 202), "interior"))

    def test_wrong_or_partial_text_is_not_a_witness(self):
        self.assertEqual(self.witness(tsv(("Open", "bookmark", "review")))[0], "not-exact")
        self.assertEqual(self.witness(tsv(("Cancel", "review")))[0], "not-exact")

    def test_duplicate_and_clipped_labels_reject(self):
        phrase = ("Cancel", "bookmark", "review")
        self.assertEqual(self.witness(tsv(phrase) + tsv(phrase, block=2))[0], "ambiguous-or-clipped")
        self.assertEqual(self.witness(tsv(phrase, top=32))[0], "ambiguous-or-clipped")

    def test_no_ink_and_wrong_anchor_reject_before_ocr(self):
        def no_ocr(*_):
            self.fail("A missing witness was sent to OCR")
        blank = [[0xffffff] * 320 for _ in range(257)]
        self.assertEqual(CROP(blank, self.anchor, no_ocr)[0], "no-ink")
        self.assertEqual(CROP(self.region, (17, 52), no_ocr)[0], "out-of-geometry")

    def test_an_exact_label_aligned_to_another_control_rejects(self):
        self.assertEqual(self.witness(tsv(("Cancel", "bookmark", "review"), shift=70))[0],
                         "misaligned")


    def test_compact_presence_requires_both_exact_same_frame_anchors(self):
        def read(*_):
            return HEADER + tsv(("Cancel", "bookmark", "review"))
        stock = (
            "5\t1\t2\t1\t1\t1\t30\t80\t48\t20\t99\tNew\n"
            "5\t1\t2\t1\t1\t2\t84\t80\t60\t20\t99\twindow\n"
        )
        open_words = ("Open", "saved", "bookmark", "in", "this", "tab")
        positions = (80, 152, 223, 342, 399, 487)
        widths = (64, 64, 110, 23, 54, 73)
        opened = "".join(
            f"5\t1\t3\t1\t1\t{i}\t{x}\t448\t{w}\t24\t99\t{word}\n"
            for i, (word, x, w) in enumerate(zip(open_words, positions, widths), 1)
        )
        label = "cancelbookmarkreview"
        for incomplete in (stock, opened, tsv(("Cancel", "bookmark", "review"))):
            self.assertIsNone(OBSERVE(self.region, HEADER + incomplete, label, "present", read))
        self.assertEqual(OBSERVE(self.region, HEADER + stock + opened, label, "present", read),
                         (159, 202))
        # A foreground mark cut by the exact crop boundary is not a witness.
        self.region[192][100] = 0x252138
        self.assertIsNone(OBSERVE(self.region, HEADER + stock + opened, label, "present", read))

    def test_wide_and_absence_keep_the_existing_exact_full_frame_classifier(self):
        def no_crop(*_):
            self.fail("The compact positive crop must not be used")
        full = HEADER + tsv(("Cancel", "bookmark", "review"))
        label = "cancelbookmarkreview"
        self.assertEqual(OBSERVE(self.region, full, label, "absent", no_crop), (127, 10))
        wide = [row + [0xffffff] * 400 for row in self.region]
        self.assertEqual(OBSERVE(wide, full, label, "present", no_crop), (127, 10))


if __name__ == "__main__":
    unittest.main()
