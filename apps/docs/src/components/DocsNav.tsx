import { SidebarNav, SidebarNavItem } from "@byearlybird/ui";

export type NavGroup = {
  label: string;
  pages: { label: string; href: string; isCurrent: boolean }[];
};

export function DocsNav({ groups }: { groups: NavGroup[] }) {
  return (
    <SidebarNav aria-label="Pages">
      {groups.map((group) => (
        <div key={group.label} className="mb-6">
          <p className="mb-1 px-3 text-caption font-bold text-text-muted">{group.label}</p>
          {group.pages.map((page) => (
            <SidebarNavItem key={page.href} href={page.href} active={page.isCurrent}>
              {page.label}
            </SidebarNavItem>
          ))}
        </div>
      ))}
    </SidebarNav>
  );
}
