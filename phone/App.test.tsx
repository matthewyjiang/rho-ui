import { open, test } from "nsh/test";

for (const colorScheme of ["light", "dark"] as const) {
  test(`unpaired phone ${colorScheme}`, async () => {
    const app = await open(".", {
      width: 393, height: 852, safeArea: { top: 59, bottom: 34 }, colorScheme,
    });
    await app.waitFor("label:Pair a machine");
    await app.screenshot(`shots/${colorScheme}-empty.png`);
    await app.press("label:Pair a machine");
    await app.waitFor("label:Enter code");
    await app.screenshot(`shots/${colorScheme}-pair.png`);
    await app.press("label:Enter code");
    await app.waitFor("label:Paste");
    await app.screenshot(`shots/${colorScheme}-manual.png`);
    await app.press("label:Back");
    await app.press("label:Settings");
    await app.waitFor("text:Machines · 0");
    await app.press("label:Pair a machine");
    await app.waitFor("label:Enter code");
    await app.press("label:Back");
    await app.waitFor("text:Machines · 0");
  });
}
