import { data, List, Panel, Text } from "rho-ui";

interface Ticket {
  id: string;
  title: string;
  note: string;
}

const answer = data<{ tickets: Ticket[] }>();

export default () => (
  <Panel>
    <List items={answer().tickets} empty="No tickets.">
      {(ticket) => <Text>{`${ticket().id}: ${ticket().title}`}</Text>}
    </List>
  </Panel>
);
