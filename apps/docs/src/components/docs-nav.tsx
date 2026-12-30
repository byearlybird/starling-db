import { SidebarNav, SidebarNavItem } from "@byearlybird/ui";

export type NavGroup = { label: string; pages: { title: string; path: string }[] };

type DocsNavProps = { groups: NavGroup[]; currentPath: string | null };

export function DocsNav({ groups, currentPath }: DocsNavProps) {
  return (
    <SidebarNav aria-label="Pages">
      {groups.map((group) => (
        <div key={group.label} className="mb-6">
          <p className="mb-1 px-3 text-caption font-bold text-text-muted">{group.label}</p>
          {group.pages.map(({ title, path }) => (
            <SidebarNavItem key={path} href={path} active={path === currentPath}>
              {title}
            </SidebarNavItem>
          ))}
        </div>
      ))}
    </SidebarNav>
  );
}
