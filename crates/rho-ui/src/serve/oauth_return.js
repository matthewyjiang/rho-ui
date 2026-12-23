// Hands this tab's address to the page of Rho UI that started the sign-in
// (`src/web/mcp_return.rs`), and to nothing else. Only that page answers,
// once its Rho took the address.
const says = document.getElementById("says");
const copy = document.getElementById("copy");
const address = location.href;
const channel = new BroadcastChannel("rho-ui-mcp-return");

// Rho UI's tab is behind this one, where a browser may run each step of its
// work a second late, and it takes about five steps to answer. A later
// answer still counts.
const unheard = setTimeout(() => {
  says.textContent = "Copy this tab's address and paste it into Rho UI.";
  copy.hidden = false;
}, 10000);

channel.onmessage = ({ data }) => {
  if (data?.taken !== address) return;
  clearTimeout(unheard);
  channel.close();
  // The code is of no more use, so it needn't stay in the address bar.
  history.replaceState(null, "", location.pathname);
  copy.hidden = true;
  says.textContent = "Rho UI has the sign-in. You can close this tab.";
};
copy.onclick = async () => {
  try {
    await navigator.clipboard.writeText(address);
    copy.textContent = "Copied";
  } catch {
    copy.hidden = true;
  }
};
if (location.search) {
  channel.postMessage({ returned: address });
} else {
  // Loaded again after the code was taken, there is nothing to hand over.
  clearTimeout(unheard);
  says.textContent = "You can close this tab.";
}
