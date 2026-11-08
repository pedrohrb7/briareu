// Copy to the clipboard from the WebView. The async Clipboard API needs a secure context and a
// user gesture; WebKitGTK may refuse it, so there is a fallback through a selected textarea and
// `execCommand("copy")`, which every WebView still supports.

function copyWithSelection(text: string): boolean {
  const area = document.createElement("textarea");
  area.value = text;
  area.setAttribute("readonly", "");
  area.setAttribute("aria-hidden", "true");
  area.style.position = "fixed";
  area.style.top = "0";
  area.style.left = "0";
  area.style.opacity = "0";
  const opener = document.activeElement;
  document.body.append(area);
  area.select();
  try {
    // Deprecated but the only copy that works without the async API; every WebView still has it.
    // eslint-disable-next-line @typescript-eslint/no-deprecated
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
    if (opener instanceof HTMLElement) {
      opener.focus();
    }
  }
}

/** Resolves to whether the text reached the clipboard; never rejects. */
export async function copyText(text: string): Promise<boolean> {
  if (typeof navigator !== "undefined" && "clipboard" in navigator) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Refused (permission, focus, insecure context): use the fallback.
    }
  }
  return copyWithSelection(text);
}
