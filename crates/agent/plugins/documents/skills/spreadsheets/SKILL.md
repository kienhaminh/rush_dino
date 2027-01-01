---
name: spreadsheets
description: Create Excel spreadsheets (XLSX), CSV or TSV. Check formulas, row changes, cells and totals.
metadata:
  category: productivity
---

# Spreadsheets

Read the sheet and check column names and units before calculating. Use `documents` → `create_artifact` with CSV input for a new XLSX, plain digits and ISO dates like 2026-12-24. Use `edit_file` with cell edits for an existing XLSX.

- Give CSV or TSV a header row. Quote CSV cells containing commas. Use English formula names, e.g. `=SUM(E2:E9)`, for calculated values. Keep space below and to the right for FILTER, SORT or UNIQUE results. Reads include formulas and computed `values`. Pages and charts see computed values only.
- Recheck totals after row or column changes. Compare a sample calculation against the source and verify headers, dates and empty cells in the saved file.
