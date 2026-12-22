"""Pure CPU tests of fixed-shape preprocessing, placement and quality gates."""
from pathlib import Path
import runpy
import unittest

import numpy as np
from PIL import Image

ov = runpy.run_path(str(Path(__file__).with_name('runtime-openvino.py')))


class OpenVinoTests(unittest.TestCase):
    def test_letterbox_round_trip(self):
        for size, expected in [((548, 342), (0, 96, 512, 416)),
                               ((342, 548), (96, 0, 416, 512)),
                               ((512, 301), (0, 105, 512, 406)),
                               ((9, 9), (0, 0, 512, 512))]:
            with self.subTest(size=size):
                image = Image.new('RGBA', size, (255, 0, 0, 127))
                image.putpixel((0, 0), (255, 0, 0, 0))
                tensor, box = ov['prepare'](image)
                self.assertEqual(box, expected)
                self.assertEqual(tensor.shape, (1, 3, 512, 512))
                np.testing.assert_equal(tensor[0, :, 256, 256], [1, -1, -1])
                raw = np.zeros((1, 1, 512, 512), dtype=np.float32)
                x, y, right, bottom = box
                raw[:, :, y:bottom, x:right] = 1
                restored = ov['restore'](raw, box, image)
                np.testing.assert_equal(restored, np.asarray(image.getchannel('A')))

    def test_invalid_output(self):
        for raw in (np.zeros((512, 512)), np.full((1, 1, 512, 512), np.nan)):
            with self.assertRaises(ValueError):
                ov['restore'](raw, (0, 0, 512, 512), Image.new('RGBA', (1, 1)))

    def test_execution_devices(self):
        self.assertEqual(ov['placement']('NPU', 'NPU'), ['NPU'])
        self.assertEqual(ov['placement']('GPU', ['GPU.0']), ['GPU.0'])
        for actual in ([], ['CPU'], ['GPU.0', 'CPU'], 'AUTO', 'GPU,CPU', 'GPU.0,CPU', ['GPU.0', 'GPU.1']):
            with self.assertRaises(ValueError):
                ov['placement']('GPU', actual)

    def test_quality_boundary(self):
        a = np.array([[0, 255]], dtype=np.uint8)
        self.assertEqual(ov['compare'](a, np.array([[3, 252]], np.uint8))['status'], 'passed')
        bad = ov['compare'](a, np.array([[4, 0]], np.uint8))
        self.assertEqual(bad['status'], 'mismatch')
        self.assertEqual(bad['pixelsOver3'], 2)
        self.assertEqual(bad['maxAlphaError'], 255)


if __name__ == '__main__':
    unittest.main()
