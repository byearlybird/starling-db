# @starlingdb/mono

[Starling Mono](https://claude.ai/artifact/M8gtr2VrmDunUzpNEZ4Gsg), the design system, as CSS and
React components, for the four tasks apps in `apps/`. It's a workspace package, used from
source: there is no build step.

```tsx
import "@starlingdb/mono/styles.css";
import { Button, Page, TaskList } from "@starlingdb/mono";
```

| File                         | What it holds                                                                                                                |
| ---------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `src/tokens.css`             | The system's tokens and its three Geist faces (`fonts/`). Light by default; dark follows the device's setting.               |
| `src/components.css`         | The system's own styles for those components, as its `components/bundle.css` has them.                                       |
| `src/components.tsx`         | `Button`, `TextField`, `Checkbox` and `SyncStatus`, as the system's `bundle.js` draws them, in typed React.                  |
| `src/app.tsx`, `src/app.css` | What the example apps share: `Page`, `NameForm`, `AddForm`, `EditableText`, `TaskList`, `OpenList`, `Panel` and `ShareLink`. |

The design system is the source of truth: change a token or a component there first, then copy it
here. The system also has `Select`, `Tabs`, `LabelChip`, status and priority glyphs, `IssueCard`
and `BoardColumn`, which the tasks apps don't use.
