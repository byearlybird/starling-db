# @starlingdb/mono

This package is the [Starling Mono](https://claude.ai/artifact/M8gtr2VrmDunUzpNEZ4Gsg) design
system as CSS and React components. The four tasks apps in `apps/` use it. It's a workspace package
used from source, so there is no build step.

```tsx
import "@starlingdb/mono/styles.css";
import { Button, Page, TaskList } from "@starlingdb/mono";
```

| File                         | What it holds                                                                                                                 |
| ---------------------------- | ----------------------------------------------------------------------------------------------------------------------------- |
| `src/tokens.css`             | The system's tokens and its three Geist faces (`fonts/`). Light by default; dark follows the device's setting.                |
| `src/components.css`         | The system's own styles for the components below, copied from its `components/bundle.css`.                                    |
| `src/components.tsx`         | `Button`, `TextField`, `Checkbox` and `SyncStatus` in typed React, drawn as the system's `bundle.js` draws them.              |
| `src/app.tsx`, `src/app.css` | Parts the example apps share: `Page`, `NameForm`, `AddForm`, `EditableText`, `TaskList`, `OpenList`, `Panel` and `ShareLink`. |

The design system is the source of truth. To change a token or a component, change it there first,
then copy it here. The system also has `Select`, `Tabs`, `LabelChip`, status and priority glyphs,
`IssueCard` and `BoardColumn`. The tasks apps don't use these.
