import { act, Button, data, Field, List, Panel, Row, signal } from "rho-ui";

type Todo = { id: string; title: string };

const todos = data<Todo[]>();
const title = signal("");

async function add() {
  await act("add", { title: title() });
  title.set("");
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
