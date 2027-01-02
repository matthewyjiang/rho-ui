// Every component of `rho-ui`, in one small panel that works.
import {
  act, Button, Checkbox, computed, copy, data, Dialog, Field, Footer, List, Markdown, Menu, MenuItem, MenuLine, Notice, now, openLink, Panel, Row,
  saved, Search, Segmented, Select, signal, Switch, Tabs, Text, Toolbar,
} from "rho-ui";

type Build = { id: number; title: string; state: "passed" | "failed" | "waiting"; took: string; note?: string };
type Setup = { name: string; notes: string; branch: string; deploy: boolean };

const program = data<{ builds: Build[]; settings: Setup }>();

const part = signal("builds");
const search = signal("");
const state = saved("state", "all");
const order = saved("order", "newest");
/** The build whose row is open. */
const opened = saved("opened", 0);
const adding = signal(false);
const title = signal("");
const added = signal("");
/** The build that the user is asked about. */
const deleting = signal<Build | null>(null);
/** The notes as typed, by build: a long list uses a row again for another item. */
const typed = signal<Record<number, string>>({});
const note = (build: Build) => typed()[build.id] ?? build.note ?? "";
/** The settings as typed: a tab's part is made anew each time it shows. */
const edits = signal<Partial<Setup>>({});
const sure = signal(false);

const builds = computed(() => {
  const found = program().builds.filter(
    (build) => (state() === "all" || build.state === state()) && build.title.toLowerCase().includes(search().toLowerCase()),
  );
  return order() === "newest" ? found : [...found].reverse();
});

const LOOK = {
  passed: { icon: "circle-check", tone: "success", state: "Passed" },
  failed: { icon: "circle-x", tone: "danger", state: "Failed" },
  waiting: { icon: "circle-dashed", tone: "warning", state: "Waiting" },
} as const;

const REPORT = {
  passed: "All tests passed.",
  failed: '**One test failed:** `remembers_the_user`\n\n```rust\nassert!(page.says("Welcome back"));\n```',
  waiting: "Nothing ran yet.",
};

async function add() {
  await act("add", { title: title() });
  added.set(title());
  title.set("");
}

const Builds = () => (
  <>
    <Toolbar end={<Button look="primary" icon="plus" label="New…" onPress={() => adding.set(true)} />}>
      <Search value={search()} placeholder="Search" onChange={search.set} />
      <Segmented
        label="State"
        choices={[{ value: "all", label: "All" }, { value: "failed", label: "Failed" }, { value: "waiting", label: "Waiting" }]}
        value={state()}
        onChange={state.set}
      />
      <Select
        label="Order"
        choices={[{ value: "newest", label: "Newest first" }, { value: "oldest", label: "Oldest first" }]}
        value={order()}
        onChange={order.set}
      />
    </Toolbar>
    {added() && <Notice tone="success" onClose={() => added.set("")}>{`“${added()}” waits for its turn.`}</Notice>}
    <List items={builds()} empty={search() ? "No build matches." : "No builds."}>
      {(build) => (
        <Row
          {...LOOK[build().state]}
          title={build().title}
          detail={[`#${build().id}`, build().note].filter(Boolean).join(" · ")}
          note={build().took}
          open={opened() === build().id}
          onOpen={(open) => opened.set(open ? build().id : 0)}
          end={<Button look="ghost" icon="play" name="Run" onPress={() => act("run", { id: build().id })} />}
          menu={
            <>
              <MenuItem icon="play" label="Run" onPress={() => act("run", { id: build().id })} />
              <MenuItem icon="upload" label="Publish" onPress={() => act("publish", { id: build().id })} />
              <MenuItem icon="download" label="Download" disabled onPress={() => {}} />
              <MenuItem icon="copy" label="Copy title" onPress={() => copy(build().title)} />
              <MenuItem icon="external-link" label="Open in browser" onPress={() => openLink(`https://example.com/builds/${build().id}`)} />
              <MenuLine />
              <MenuItem icon="trash" label="Delete…" danger onPress={() => deleting.set(build())} />
            </>
          }
        >
          <Markdown text={REPORT[build().state]} />
          <Field
            label="Note"
            lines={2}
            value={note(build())}
            onChange={(text) => typed.set({ ...typed(), [build().id]: text })}
            onSubmit={() => act("note", { id: build().id, text: note(build()) })}
          />
        </Row>
      )}
    </List>
    <Dialog
      open={adding()}
      title="New build"
      onClose={() => adding.set(false)}
      confirm={{ label: "Add", disabled: !title(), onPress: add }}
    >
      <Field label="Title" value={title()} onChange={title.set} />
    </Dialog>
    <Dialog
      open={!!deleting()}
      title="Delete this build?"
      onClose={() => deleting.set(null)}
      confirm={{ label: "Delete", danger: true, onPress: () => act("delete", { id: deleting()?.id }) }}
    >
      <Text>{`“${deleting()?.title}” and its logs are gone for good.`}</Text>
    </Dialog>
  </>
);

const Settings = () => {
  const setup = () => ({ ...program().settings, ...edits() });
  const edit = (change: Partial<Setup>) => edits.set({ ...edits(), ...change });
  const spaced = () => setup().name.includes(" ");
  return (
    <>
      <Field label="Name" value={setup().name} onChange={(name) => edit({ name })} error={spaced() ? "A name has no spaces." : undefined} />
      <Field label="Notes" lines={3} placeholder="For whoever is on call" value={setup().notes} onChange={(notes) => edit({ notes })} />
      <Field label="Machine" value="build-1" disabled onChange={() => {}} />
      <Select label="Branch" choices={["main", "next", "stable"]} value={setup().branch} onChange={(branch) => edit({ branch })} />
      <Switch label="Deploy when it passes" checked={setup().deploy} onChange={(deploy) => edit({ deploy })} />
      <Checkbox label="I told the others" checked={sure()} onChange={sure.set} />
      <Button look="primary" label="Save" disabled={!sure() || spaced()} onPress={() => act("save", setup())} />
    </>
  );
};

const Buttons = () => {
  const wide = signal(false);
  return (
    <>
      <Text strong>What a button can be</Text>
      <Button look="primary" label="Primary" onPress={() => act("run", { id: 1 })} />
      <Button label="Outline" onPress={() => act("run", { id: 1 })} />
      <Button look="ghost" label="Ghost" onPress={() => act("run", { id: 1 })} />
      <Button look="danger" icon="trash" label="Danger" onPress={() => act("run", { id: 1 })} />
      <Button label="Disabled" disabled onPress={() => {}} />
      <Button label="Fails" onPress={() => act("publish", { id: 1 })} />
      <Menu label="View">
        <MenuItem label="Wide" checked={wide()} onPress={() => wide.set(!wide())} />
        <MenuItem label="Refresh" icon="refresh-cw" onPress={() => act("run", { id: 1 })} />
      </Menu>
    </>
  );
};

export default () => (
  <Panel>
    <Tabs
      choices={[{ value: "builds", label: "Builds" }, { value: "settings", label: "Settings" }, { value: "buttons", label: "Buttons" }]}
      value={part()}
      onChange={part.set}
    />
    {part() === "builds" ? <Builds /> : part() === "settings" ? <Settings /> : <Buttons />}
    <Footer>{`${program().builds.length} builds · ${new Date(now() * 1000).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" })}`}</Footer>
  </Panel>
);
