// A browser blocks a tab opened after a wait, as it is no longer the answer to
// a tap: the tab opens empty at once and gets its address when that is known.
export async function openLater(address: () => Promise<string | null>): Promise<void> {
  const tab = window.open("", "_blank");
  // The page that opens must not reach back into this one.
  if (tab) tab.opener = null;
  const url = await address();
  if (!url) tab?.close();
  else if (tab) tab.location.replace(url);
  else window.location.assign(url);
}
