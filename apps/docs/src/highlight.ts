import { createHighlighter } from "shiki";

// Vitesse's colors, darkened or lightened until they are easy to read on the site's surfaces.
const LIGHT = {
  "#59873a": "#4b7231",
  "#b56959": "#96574a",
  "#b5695977": "#96574afd",
  "#999999": "#686868",
  "#b07d48": "#876037",
  "#ab5959": "#9e5252",
  "#2e8f82": "#25746a",
  "#998418": "#786713",
  "#a0ada0": "#636b63",
  "#2f798a": "#2c7181",
};
const DARK = {
  "#4d9375": "#55987b",
  "#666666": "#8b8b8b",
  "#c98a7d77": "#c98a7de4",
  "#758575dd": "#818f81fe",
};

const highlighter = await createHighlighter({
  themes: ["vitesse-light", "vitesse-dark"],
  langs: ["ts", "bash"],
});

/** The code as a `<pre>`. Throws if `lang` is not one of the languages above. */
export function highlight(code: string, lang: string): string {
  return highlighter.codeToHtml(code, {
    lang,
    themes: { light: "vitesse-light", dark: "vitesse-dark" },
    defaultColor: "light-dark()",
    colorReplacements: { "vitesse-light": LIGHT, "vitesse-dark": DARK },
  });
}
