import assert from "node:assert/strict";
import test from "node:test";

import { normalizeChangeFile } from "./normalize-changesets.mjs";

test("joins hand-wrapped prose in a change file", () => {
  const input = `---
default: patch
---

# A change

The first line of a paragraph
continues here and ends
on a third line.
`;
  assert.equal(
    normalizeChangeFile(input),
    `---
default: patch
---

# A change

The first line of a paragraph continues here and ends on a third line.
`,
  );
});

test("keeps blank lines between paragraphs", () => {
  const input = `---
default: patch
---

# A change

First paragraph
wrapped.

Second paragraph
wrapped.
`;
  assert.equal(
    normalizeChangeFile(input),
    `---
default: patch
---

# A change

First paragraph wrapped.

Second paragraph wrapped.
`,
  );
});

test("leaves headings, lists, tables and fenced code alone", () => {
  const input = `---
default: patch
---

# A change

## Details

- first item
- second item

| a | b |
| - | - |
| 1 | 2 |

\`\`\`sh
echo hello
echo world
\`\`\`

A prose paragraph
that should be joined.
`;
  assert.equal(
    normalizeChangeFile(input),
    `---
default: patch
---

# A change

## Details

- first item
- second item

| a | b |
| - | - |
| 1 | 2 |

\`\`\`sh
echo hello
echo world
\`\`\`

A prose paragraph that should be joined.
`,
  );
});

test("joins wrapped list items", () => {
  const input = `# A change

- **First item.** This line is
  continued with indentation.
- **Second item.** Another
  continuation.

After the list.
`;
  assert.equal(
    normalizeChangeFile(input),
    `# A change

- **First item.** This line is continued with indentation.
- **Second item.** Another continuation.

After the list.
`,
  );
});

test("keeps a fenced block inside a list intact", () => {
  const input = `- first item
  \`\`\`sh
  echo hello
  echo world
  \`\`\`
`;
  assert.equal(normalizeChangeFile(input), input);
});

test("keeps an explicit Markdown hard break", () => {
  const input = `# A change

First line  
second line.
`;
  assert.equal(
    normalizeChangeFile(input),
    `# A change

First line  
second line.
`,
  );
});

test("is idempotent", () => {
  const input = `---
default: patch
---

# A change

A paragraph
that wraps.
`;
  const once = normalizeChangeFile(input);
  assert.equal(normalizeChangeFile(once), once);
});
