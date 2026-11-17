import { tick } from 'svelte';
import { api } from './api';
import { store } from './store.svelte';

declare global {
  interface Window {
    /** Android only: opens the system print dialog (MainActivity.kt). */
    FerritePrint?: { print(title: string): void };
  }
}

/**
 * The note as printed. `App.svelte` renders it into `.print-sheet`, which is
 * hidden on screen and is the only thing shown when printing (themes.css).
 */
export const printSheet = $state({ html: '' });

/** Web images can take a moment; print once they've loaded or failed, or after a few seconds. */
function imagesSettled(root: HTMLElement, ms = 8000): Promise<unknown> {
  const pending = [...root.querySelectorAll('img')]
    .filter((img) => !img.complete)
    .map(
      (img) =>
        new Promise((resolve) => {
          img.addEventListener('load', resolve, { once: true });
          img.addEventListener('error', resolve, { once: true });
        }),
    );
  return Promise.race([Promise.all(pending), new Promise((resolve) => setTimeout(resolve, ms))]);
}

/** The first line of the note, safe as a file name ("Save as PDF" suggests it). */
function fileTitle(root: HTMLElement): string {
  const first = root.firstElementChild?.textContent ?? '';
  const title = first
    .split('\n')[0]
    .replace(/[\\/:*?"<>|]/g, '')
    .trim()
    .slice(0, 80);
  return title || 'Note';
}

/**
 * Opens the system print dialog for the open note, where "Save as PDF" (or
 * "Microsoft Print to PDF") makes the PDF. Prints the preview, so markdown,
 * tasks and web images come out as rendered, on white paper whatever the look.
 */
export async function printNote() {
  const note = store.current;
  if (!note) return;
  try {
    await store.flush();
    printSheet.html = await api.renderMarkdown(note.id);
    await tick();
    const root = document.querySelector<HTMLElement>('.print-sheet');
    if (!root) return;
    await imagesSettled(root);
    const title = fileTitle(root);

    if (window.FerritePrint) {
      window.FerritePrint.print(title);
      return;
    }
    // WebView2 and WebKitGTK suggest the page title as the PDF's file name.
    const oldTitle = document.title;
    document.title = title;
    window.addEventListener('afterprint', () => (document.title = oldTitle), { once: true });
    // macOS's WebView ignores window.print(); Rust opens the dialog there.
    if (/Macintosh/.test(navigator.userAgent)) await api.printPage();
    else window.print();
  } catch (e) {
    store.fail(e);
  }
}
