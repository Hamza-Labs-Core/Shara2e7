# SPDX-License-Identifier: MPL-2.0
"""Read the actual page destinations with PDFium, independently of the exporter."""
import ctypes
import pathlib
import sys
import pypdfium2 as pdfium
import pypdfium2.raw as api

for layout, expected in enumerate(([3, 2, 1, 4], [3, 2, 1, 4], [1, 1, 0, 2])):
    doc = pdfium.PdfDocument(pathlib.Path(sys.argv[1]) / f"links-{layout}.bin")
    targets = []
    for page in doc:
        position = ctypes.c_int()
        link = api.FPDF_LINK()
        while api.FPDFLink_Enumerate(page, ctypes.byref(position), ctypes.byref(link)):
            dest = api.FPDFLink_GetDest(doc, link)
            assert dest
            targets.append(api.FPDFDest_GetDestPageIndex(doc, dest))
        page.close()
    assert targets == expected, (layout, targets)
    doc.close()
