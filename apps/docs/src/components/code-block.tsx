import { CheckIcon, CopyIcon } from "@phosphor-icons/react/dist/ssr";
import { highlight } from "../highlight";

type CodeBlockProps = {
  code: string;
  lang: string;
  title?: string;
  /** Leaves out the bar that marks a shell command as one. */
  bare?: boolean;
};

/** src/client/page.ts makes the button work. */
export function CodeBlock({ code, lang, title, bare = false }: CodeBlockProps) {
  const isTerminal = lang === "bash" && !bare;
  return (
    <figure className="code-block">
      {title && (
        <figcaption>
          <span>{title}</span>
        </figcaption>
      )}
      {isTerminal && <div className="code-terminal-bar" aria-hidden="true" />}
      <div className="code-body">
        <div dangerouslySetInnerHTML={{ __html: highlight(code, lang) }} />
        <button type="button" data-copy aria-label="Copy the code">
          <CopyIcon aria-hidden="true" />
          <CheckIcon aria-hidden="true" />
        </button>
      </div>
    </figure>
  );
}
