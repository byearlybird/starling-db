import { useEffect, useState, type ReactNode } from "react";
import {
  AddForm,
  Button,
  EditableText,
  NameForm,
  OpenList,
  Page,
  Panel,
  ShareLink,
  TaskList,
} from "@starlingdb/mono";
import { linkedProject, personLink } from "./secret";
import {
  createProject,
  inviteLink,
  joinProject,
  leaveProject,
  removeMembers,
  secret,
  me,
  useDatabase,
  useProjects,
  useQuery,
  useSyncStatus,
  type ProjectKey,
} from "./client";

const EYEBROW = "Starling example · Tasks shared encrypted";

const invite = linkedProject();

type Projects = NonNullable<ReturnType<typeof useProjects>>["joined"];
type Project = Projects[number];

type Moved = { project: string; link: string; stay: string[] };

export function App() {
  const status = useSyncStatus();
  const home = useDatabase("home");
  const { data: name } = useQuery("home", "name");
  const [selected, setProject] = useState<string>();
  // Projects stay open while the app is open. So each stays in step, and the list shows every change at once.
  const projects = useProjects();
  const project = selected && !projects?.left.includes(selected) ? selected : undefined; // Left the project, so go back to the list.
  const [moved, setMoved] = useState<Moved>();
  const [error, setError] = useState<string>();

  // Join the project in the link, once there's a name to join as.
  useEffect(() => {
    if (!name || !invite) return;
    joinProject(home, invite).then(setProject, (error: Error) =>
      setError(`Couldn't join the project: ${error.message}`),
    );
  }, [!name]);

  if (name === undefined || !projects) return null;
  if (!name) {
    return (
      <Page>
        <Page.Header status={status}>
          <Page.Eyebrow>{EYEBROW}</Page.Eyebrow>
          <Page.Title>Welcome</Page.Title>
        </Page.Header>
        <NameForm
          hint="The people you share projects with see it. The server doesn't."
          onSave={(name) => home.mutate.setName(name)}
        />
      </Page>
    );
  }
  if (project) {
    const joined = projects.joined.find(({ id }) => id === project);
    if (!joined) return null; // Just added, and the list of projects hasn't loaded again yet.
    return (
      <ProjectView
        key={project}
        project={joined}
        back={() => setProject(undefined)}
        moved={moved?.project === project ? moved : undefined}
      >
        <Members
          project={{ id: joined.id, secret: joined.secret, key: joined.key }}
          onMoved={(moved) => {
            setMoved(moved);
            setProject(moved.project);
          }}
        />
      </ProjectView>
    );
  }
  return <ProjectList projects={projects.joined} open={setProject} error={error} />;
}

function ProjectList({
  projects,
  open,
  error,
}: {
  projects: Projects;
  open: (id: string) => void;
  error?: string;
}) {
  const status = useSyncStatus();
  const home = useDatabase("home");
  // A project is listed once its name has loaded.
  const named = sortByName(
    projects.flatMap(({ id, name }) => (name === undefined ? [] : [{ id, name }])),
  );
  const [sharing, setSharing] = useState(false);

  return (
    <Page>
      <Page.Header status={status}>
        <Page.Eyebrow>{EYEBROW}</Page.Eyebrow>
        <Page.Title>Projects</Page.Title>
      </Page.Header>
      {error && <p className="app-error">{error}</p>}
      <AddForm
        placeholder="Project name"
        action="Create project"
        onAdd={async (name) => open(await createProject(home, name))}
      />
      <OpenList
        items={named}
        empty="No projects yet. Create one, or open an invite link."
        onOpen={open}
      />
      <div className="app-actions">
        <Button onClick={() => setSharing(!sharing)}>
          {sharing ? "Hide the link" : "Add a device"}
        </Button>
      </div>
      {sharing && (
        <Panel title="Add a device">
          <ShareLink
            link={personLink(secret)}
            intro="Scan this with your phone, or open the link on another computer, to see your projects there too."
            warning="This link holds your secret: it makes a device you, with all your projects. Keep it to your own devices. The server never gets it."
          />
        </Panel>
      )}
    </Page>
  );
}

function ProjectView(props: {
  project: Project;
  back: () => void;
  moved?: Moved;
  /** The members panel, shown on request. */
  children: ReactNode;
}) {
  const { back, moved, children } = props;
  // What the opener takes. Without the name, so a rename doesn't look like another project.
  const { id, key } = props.project;
  const project = { id, key };
  const home = useDatabase("home");
  const db = useDatabase(["project", project]);
  const status = useSyncStatus();
  // "gone" means a member moved the project to a new secret and closed its relay.
  const closed = useSyncStatus(["project", project]) === "gone";
  const { data: tasks } = useQuery(["project", project], "tasks");
  const { data: name } = useQuery(["project", project], "name");
  const [showMembers, setShowMembers] = useState(false);
  if (!tasks || name === undefined) return null;

  if (closed) {
    return (
      <Page>
        <Page.Header status={status}>
          <Page.Back onClick={back}>← Projects</Page.Back>
          <Page.Title>{name}</Page.Title>
        </Page.Header>
        <Panel title="This project moved">
          <p className="app-note">
            A member moved it to a new link, to leave someone out, and closed this one. If you're
            still in it, ask them for the new link.
          </p>
          <div className="app-actions">
            <Button onClick={() => leaveProject(home, id, db)}>Remove project from list</Button>
          </div>
        </Panel>
      </Page>
    );
  }

  return (
    <Page>
      <Page.Header status={status}>
        <Page.Back onClick={back}>← Projects</Page.Back>
        <EditableText
          className="app-title"
          value={name}
          label="Project name"
          onRename={(name) => db.mutate.rename(name)}
        />
      </Page.Header>
      {moved && (
        <Panel title="Moved to a new link">
          <ShareLink
            link={moved.link}
            intro={
              moved.stay.length
                ? `Send it to ${moved.stay.join(", ")}: the old link no longer works.`
                : "No one else is in it yet."
            }
            warning="Whoever opens this link can read and change the project. The server never gets it."
          />
        </Panel>
      )}
      <AddForm
        placeholder="What needs doing?"
        action="Add task"
        onAdd={(title) => db.mutate.add(title)}
      />
      <TaskList
        tasks={tasks}
        onDone={(task, done) => db.mutate.setDone(task, done)}
        onRename={(task, title) => db.mutate.renameTask(task, title)}
        onDelete={(task) =>
          confirm(`Delete "${task.values.title}" for everyone in the project?`) &&
          db.mutate.removeTask(task.id)
        }
      />
      <div className="app-actions">
        <Button onClick={() => setShowMembers(!showMembers)}>
          {showMembers ? "Hide members" : "Show members"}
        </Button>
      </div>
      {showMembers && children}
    </Page>
  );
}

function Members({
  project,
  onMoved,
}: {
  project: ProjectKey & { secret: string };
  onMoved: (moved: Moved) => void;
}) {
  const home = useDatabase("home");
  const db = useDatabase(["project", project]);
  const { data: members = [] } = useQuery(["project", project], "members", me);
  const [link, setLink] = useState<string>();

  async function remove(member: (typeof members)[number]) {
    const stay = members
      .filter((other) => other !== member && !other.you)
      .map((other) => other.name);
    const message =
      `Remove ${member.name}? The server can't tell who's in a project, so this moves it to a new link that ` +
      `${member.name} won't get, and deletes the old copy.` +
      (stay.length ? ` You'll need to send the new link to ${stay.join(", ")}.` : "");
    if (!confirm(message)) return;
    const { id, link } = await removeMembers(home, project.id, db, [member.id]);
    onMoved({ project: id, link, stay });
  }

  return (
    <Panel title="Members">
      <ul className="app-members">
        {members.map((member) => (
          <li key={member.id}>
            <span>
              {member.name}
              {member.you && <span className="app-tag">You</span>}
            </span>
            {!member.you && (
              <Button variant="danger" size="sm" onClick={() => remove(member)}>
                Remove member
              </Button>
            )}
          </li>
        ))}
      </ul>
      {link ? (
        <ShareLink
          link={link}
          intro="Send this to the person you're inviting, or let them scan it."
          warning="The link holds the project's secret: whoever opens it can read and change the project. The server never gets it."
        />
      ) : (
        <div className="app-actions">
          <Button variant="primary" onClick={() => setLink(inviteLink(project.secret))}>
            Invite someone
          </Button>
          <Button
            variant="danger"
            onClick={() => confirm("Leave this project?") && leaveProject(home, project.id, db)}
          >
            Leave project
          </Button>
        </div>
      )}
    </Panel>
  );
}

function sortByName<T extends { name: string }>(list: T[]) {
  return list.sort((a, b) => a.name.localeCompare(b.name));
}
