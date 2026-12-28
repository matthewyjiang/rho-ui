import { act, Button, data, Field, List, Panel, Row, signal } from "rho-ui";

type Todo = { id: number; title: string };

const todos = data<Todo[]>();
const title = signal("");

async function add() {
  // Empty at once: Enter and Add are two controls, and the next to-do can be typed meanwhile.
  const adding = title();
  title.set("");
  try {
    await act("add", { title: adding });
  } catch (error) {
    title.set(title() || adding);
    throw error;
  }
}

export default () => (
  <Panel>
    <Field label="New" value={title()} onChange={title.set} onSubmit={add} />
    <Button label="Add" disabled={!title()} onPress={add} />
    <List items={todos()} empty="Nothing to do.">
      {(todo) => (
        <Row
          title={todo().title}
          end={<Button label="Done" onPress={() => act("done", { id: todo().id })} />}
        />
      )}
    </List>
  </Panel>
);
