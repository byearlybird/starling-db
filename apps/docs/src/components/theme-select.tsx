import { CaretDownIcon, CircleHalfIcon } from "@phosphor-icons/react/dist/ssr";

/** src/client/page.ts makes it work. */
export function ThemeSelect() {
  return (
    <label className="relative flex items-center text-control font-normal">
      <span className="sr-only">Theme</span>
      <CircleHalfIcon className="pointer-events-none absolute left-2" />
      <select
        data-theme-select
        autoComplete="off"
        className="cursor-pointer appearance-none rounded-detail bg-transparent py-2.5 pr-8 pl-8"
      >
        <option value="">Auto</option>
        <option value="light">Light</option>
        <option value="dark">Dark</option>
      </select>
      <CaretDownIcon className="pointer-events-none absolute right-2" weight="bold" />
    </label>
  );
}
