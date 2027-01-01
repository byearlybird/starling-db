import { ChevronDownIcon, ContrastIcon } from "lucide-react";

/** src/client/page.ts makes it work. */
export function ThemeSelect() {
  return (
    <label className="relative flex items-center text-control font-normal">
      <span className="sr-only">Theme</span>
      <ContrastIcon className="pointer-events-none absolute left-2" />
      <select
        data-theme-select
        autoComplete="off"
        className="cursor-pointer appearance-none rounded-detail bg-transparent py-2.5 pr-8 pl-8"
      >
        <option value="">Auto</option>
        <option value="light">Light</option>
        <option value="dark">Dark</option>
      </select>
      <ChevronDownIcon className="pointer-events-none absolute right-2 stroke-2" />
    </label>
  );
}
