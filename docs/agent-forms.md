# Agent forms

`request_user_input` collects structured answers from the operator and resumes the
calling run. It does not grant permissions or execute an action. Main or a
teammate can request a form through the existing input broker; its answers return
to the same waiting tool call. Web renders the admitted schema using shadcn.

## Contract

Use `kind: "form"`, `title`, and `fields` for multiple fields. Existing
`kind: "question"` requests use `prompt` and one top-level field definition.
Omitting `version` means version 1. Unsupported versions are rejected at admission.

```json
{
  "kind": "form",
  "version": 1,
  "title": "Prepare project documentation",
  "description": "Choose the scope and expected output.",
  "columns": 2,
  "sections": [
    { "id": "scope", "title": "Scope" },
    { "id": "output", "title": "Output" }
  ],
  "fields": [
    {
      "name": "scope",
      "label": "Scope",
      "section": "scope",
      "type": "radio",
      "required": true,
      "defaultValue": "project",
      "choices": [
        { "label": "Whole project", "value": "project" },
        { "label": "One module", "value": "module" }
      ]
    },
    {
      "name": "module",
      "label": "Module name",
      "section": "scope",
      "type": "text",
      "required": true,
      "maxLength": 120,
      "visibleWhen": { "field": "scope", "equals": "module" }
    },
    {
      "name": "due",
      "label": "Target date",
      "section": "output",
      "type": "date"
    },
    {
      "name": "goals",
      "label": "Goals",
      "section": "output",
      "type": "textarea",
      "maxLength": 2000
    },
    {
      "name": "confirm",
      "label": "This scope is ready",
      "section": "output",
      "type": "checkbox",
      "required": true
    }
  ],
  "submitLabel": "Continue",
  "cancelLabel": "Cancel"
}
```

Tool inputs use `choices` (strings or label/value pairs); the normalized renderer
payload uses `options`. The server assigns request/run identity. Agents cannot
supply component names, CSS, JavaScript, arbitrary actions, or event handlers.

| Type | Answer | Web component | Constraints |
| --- | --- | --- | --- |
| `text` | string | Input | minLength, maxLength |
| `textarea` | string | Textarea | minLength, maxLength |
| `number` | integer | Input | min, max |
| `select` | option value | Select | choices |
| `multiselect` | distinct option values | Select, multiple | choices |
| `radio` | option value | RadioGroup | choices |
| `checkbox` | boolean | Checkbox | required means checked |
| `boolean` | boolean | Checkbox | legacy toggle; required means an answer, false is valid |
| `date` | YYYY-MM-DD | Input, date | real calendar date |

Names and section IDs are unique. A field's `section` must identify a declared
section. Unsectioned fields render first, followed by declared sections; empty
sections are omitted. `columns` is 1 or 2, defaults to 1, and collapses to one on
phones. Native macOS uses its compact form layout and the same answer contract.

`visibleWhen` references an **earlier** field. Equality uses its typed answer,
including ordered string arrays for multiselect. Hidden fields neither require
answers nor supply values to later conditions. Their local edits are retained
when toggling visibility but are excluded from submission. Optional blank inputs
are omitted. Booleans and multiselects produce false/empty-array answers.

The server validates schema, defaults, dependencies and answers. It rejects
unknown fields, hidden-field answers, wrong types, out-of-range values and
unknown choices in forms. Legacy plain select/multiselect questions retain the native card’s free-text Other answer; use a form when choices must be strict. Invalid submissions keep the request pending for correction.
Limits are 32 fields, 8 sections, 64 choices per field and a 64 KiB schema, with
bounded text. See the tool schema and shared validator for exact limits.

## Lifecycle and verification

While waiting, the form remains editable. Submitting disables its controls.
Transport or validation errors retain answers and allow retry. Success or cancel
resolves the existing broker request; cancellation sends no values. Never encode
credentials or an unsupported permission grant as a form answer.

Run `python3 web/scripts/smoke.py --questions` after building the server and web.
It uses a disposable runtime and mock model, verifies the real question/resume
path, conditions and typed answers, and saves desktop/mobile evidence.
