import { useEffect, useState } from "react";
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
import { keyLink, linkedInvite } from "./identity";
import { server, type Member } from "./server";
import {
  client,
  key,
  person,
  useDatabase,
  useProjects,
  useQuery,
  useSyncStatus,
  type HomeDb,
} from "./client";

const EYEBROW = "Starling example · Tasks shared";

const invite = linkedInvite();

type Home = HomeDb;
type Projects = NonNullable<ReturnType<typeof useProjects>>["open"];

export function App() {
  const status = useSyncStatus();
  const home = useDatabase("home");
  const name = useQuery(home, (home) => home.name().then((name) => name ?? ""));
  const [selected, setProject] = useState<string>();
  // Projects stay open while the app is open. So each stays in step, and the list shows every change at once.
  const projects = useProjects(home);
  const project = selected && !projects?.left.includes(selected) ? selected : undefined; // Left the project, so go back to the list.
  const [error, setError] = useState<string>();

  // Join the project in the link, once there's a name to join as.
  useEffect(() => {
    if (!home || !name || !invite) return;
    server
      .join(invite.project, invite.code, name)
      .then(() => home.sync()) // The server added it to the home database, so bring that change here.
      .then(
        () => setProject(invite.project),
        (error: Error) =>
          setError(`Couldn't join the project: ${error.message}. Ask for a new invite.`),
      );
  }, [!home, !name]);

  if (!home || name === undefined || !projects) return null;
  if (!name) {
    return (
      <NameForm
        eyebrow={EYEBROW}
        status={status}
        hint="The people you share projects with see it."
        onSave={(name) => home.setName(name)}
      />
    );
  }
  if (project) {
    const db = projects.open.find(({ id }) => id === project)?.db;
    return (
      <ProjectView
        key={project}
        id={project}
        db={db}
        home={home}
        back={() => setProject(undefined)}
      />
    );
  }
  return (
    <ProjectList projects={projects.open} home={home} name={name} open={setProject} error={error} />
  );
}

function ProjectList({
  projects,
  home,
  name,
  open,
  error,
}: {
  projects: Projects;
  home: Home;
  name: string;
  open: (id: string) => void;
  error?: string;
}) {
  const status = useSyncStatus();
  const ready = projects.filter((project) => project.db);
  // Each project's name, loaded again after a change to any project. The client reports changes to every database.
  const named = useQuery(
    client,
    async () =>
      sortByName(
        await Promise.all(ready.map(async ({ id, db }) => ({ id, name: await db!.name() }))),
      ),
    [ready.map(({ id }) => id).join()],
  );
  const [sharing, setSharing] = useState(false);
  const [createError, setCreateError] = useState<string>();

  async function create(project: string) {
    try {
      const id = await server.createProject(project, name);
      await home.sync(); // The server added it to the home database, so bring that change here.
      open(id);
    } catch {
      setCreateError("Making a project needs a connection. Try again when you're online.");
    }
  }

  return (
    <Page eyebrow={EYEBROW} title="Projects" status={status}>
      {error && <p className="app-error">{error}</p>}
      <AddForm placeholder="Project name" action="Create project" onAdd={create} />
      {createError && <p className="app-error">{createError}</p>}
      <OpenList
        items={named ?? []}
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
            link={keyLink(key)}
            intro="Scan this with your phone, or open the link on another computer, to see your projects there too."
            warning="This link makes a device you. Keep it to your own devices."
          />
        </Panel>
      )}
    </Page>
  );
}

function ProjectView({
  id,
  db,
  home,
  back,
}: {
  id: string;
  db: Projects[number]["db"];
  home: Home;
  back: () => void;
}) {
  const status = useSyncStatus();
  const tasks = useQuery(db, (db) => db.tasks());
  const name = useQuery(db, (db) => db.name());
  const [showMembers, setShowMembers] = useState(false);

  if (!db || !tasks || name === undefined) return null;

  const title = (
    <EditableText
      className="app-title"
      value={name}
      label="Project name"
      onRename={(name) => db.rename(name)}
    />
  );

  return (
    <Page title={title} status={status} back={back}>
      <AddForm placeholder="What needs doing?" action="Add task" onAdd={(title) => db.add(title)} />
      <TaskList
        tasks={tasks}
        onDone={(task, done) => db.setDone(task, done)}
        onRename={(task, title) => db.renameTask(task, title)}
        onDelete={(task) =>
          confirm(`Delete "${task.values.title}" for everyone in the project?`) &&
          db.removeTask(task.id)
        }
      />
      <div className="app-actions">
        <Button onClick={() => setShowMembers(!showMembers)}>
          {showMembers ? "Hide members" : "Show members"}
        </Button>
      </div>
      {showMembers && <Members project={id} home={home} />}
    </Page>
  );
}

function Members({ project, home }: { project: string; home: Home }) {
  const you = person;
  const [members, setMembers] = useState<Member[]>();
  const load = () => server.members(project).then(setMembers, () => setMembers(undefined));
  const remove = (member: string) => server.removeMember(project, member).then(() => home.sync());
  useEffect(() => void load(), [project]);
  const [link, setLink] = useState<string>();
  const [error, setError] = useState<string>();
  if (!members) {
    return (
      <Panel title="Members">
        <p className="app-note">The member list is on the server. It shows when you're online.</p>
      </Panel>
    );
  }
  const youOwn = members.some((member) => member.person === you && member.owner);

  return (
    <Panel title="Members">
      <ul className="app-members">
        {members.map((member) => (
          <li key={member.person}>
            <span>
              {member.name}
              {member.owner && <span className="app-tag">Owner</span>}
              {member.person === you && <span className="app-tag">You</span>}
            </span>
            {youOwn && !member.owner && (
              <Button
                variant="danger"
                size="sm"
                onClick={() =>
                  confirm(`Remove ${member.name} from the project?`) &&
                  remove(member.person).then(load)
                }
              >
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
          warning="It works once, for a week. Whoever opens it can read and change this project."
        />
      ) : (
        <div className="app-actions">
          <Button
            variant="primary"
            onClick={() =>
              server
                .invite(project)
                .then(setLink, () =>
                  setError("Inviting needs a connection. Try again when you're online."),
                )
            }
          >
            Invite someone
          </Button>
          {!youOwn && (
            <Button variant="danger" onClick={() => confirm("Leave this project?") && remove(you)}>
              Leave project
            </Button>
          )}
        </div>
      )}
      {error && <p className="app-error">{error}</p>}
    </Panel>
  );
}

function sortByName<T extends { name: string }>(list: T[]) {
  return list.sort((a, b) => a.name.localeCompare(b.name));
}
