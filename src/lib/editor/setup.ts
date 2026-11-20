import { Compartment, EditorState, StateField, type Extension } from '@codemirror/state';
import {
  Decoration,
  drawSelection,
  EditorView,
  keymap,
  placeholder,
  type DecorationSet,
} from '@codemirror/view';
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands';
import { openSearchPanel, search, searchKeymap } from '@codemirror/search';
import { taskKeymap, tasks } from './checkbox';

// Defined here rather than in styles.css: CodeMirror's base theme outranks plain CSS.
const theme = EditorView.theme({
  '&': { height: '100%', fontSize: '15px' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font)', lineHeight: '1.6', padding: '12px 0 48px' },
  '.cm-content': { padding: '8px 28px', caretColor: 'var(--text)' },
  '.cm-placeholder': { color: 'var(--text-muted)' },
  // The theme decides the cursor: a thin line, or a block in Terminal.
  '.cm-cursor, .cm-dropCursor': {
    borderLeftWidth: 'var(--cursor-width)',
    borderLeftColor: 'var(--accent)',
  },
  // drawSelection paints the selection itself, so the theme can colour it.
  '.cm-selectionBackground, &.cm-focused > .cm-scroller > .cm-selectionLayer .cm-selectionBackground':
    { background: 'var(--selection)' },
  '.cm-title-line': {
    fontSize: 'var(--title-size)',
    fontWeight: 'var(--title-weight)',
    lineHeight: '1.4',
    paddingBottom: '4px',
  },
  // Find and replace panel, in the theme's colours.
  '.cm-panels': { background: 'var(--surface)', color: 'var(--text)' },
  '.cm-panels.cm-panels-top': { borderBottom: '1px solid var(--border)' },
  '.cm-panel.cm-search': {
    display: 'flex',
    flexWrap: 'wrap',
    alignItems: 'center',
    gap: '6px',
    padding: '8px 40px 8px 28px',
    fontFamily: 'var(--font)',
    fontSize: '13px',
  },
  '.cm-search br': { flexBasis: '100%', content: '""' },
  '.cm-search .cm-textfield': {
    margin: '0',
    minWidth: '0',
    flex: '1 1 160px',
    maxWidth: '280px',
    padding: '4px 8px',
    font: 'inherit',
    color: 'var(--text)',
    background: 'var(--bg)',
    border: '1px solid var(--border)',
    borderRadius: 'var(--radius-sm)',
    outline: 'none',
  },
  '.cm-search .cm-textfield:focus': { borderColor: 'var(--accent)' },
  '.cm-search .cm-button': {
    margin: '0',
    padding: '4px 10px',
    font: 'inherit',
    color: 'var(--text)',
    backgroundImage: 'none',
    background: 'var(--surface-2)',
    border: '1px solid var(--border)',
    borderRadius: 'var(--radius-sm)',
    textTransform: 'capitalize',
    cursor: 'pointer',
  },
  '.cm-search .cm-button:hover': { borderColor: 'var(--accent)' },
  '.cm-panel.cm-search label': {
    display: 'inline-flex',
    alignItems: 'center',
    gap: '4px',
    margin: '0',
    color: 'var(--text-muted)',
    fontSize: 'inherit',
  },
  '.cm-search input[type=checkbox]': { margin: '0', accentColor: 'var(--accent)' },
  '.cm-panel.cm-search [name=close]': {
    top: '6px',
    right: '12px',
    padding: '2px 6px',
    fontSize: '18px',
    color: 'var(--text-muted)',
    cursor: 'pointer',
  },
  '.cm-searchMatch': {
    background: 'color-mix(in srgb, var(--accent) 22%, transparent)',
    borderRadius: '2px',
  },
  '.cm-searchMatch.cm-searchMatch-selected': {
    background: 'color-mix(in srgb, var(--accent) 50%, transparent)',
  },
});

/** Opens the find panel; with `replace`, puts the cursor in the "replace" field. */
function openFind(view: EditorView, replace: boolean): boolean {
  openSearchPanel(view);
  if (replace) {
    view.dom.querySelector<HTMLInputElement>('.cm-search input[name=replace]')?.focus();
  }
  return true;
}

const titleLine = Decoration.line({ class: 'cm-title-line' });

/** The first line is the note's title (the list uses it), so it looks like one. */
const title: Extension = StateField.define<DecorationSet>({
  create: (state) => Decoration.set([titleLine.range(state.doc.line(1).from)]),
  update: (deco, tr) =>
    tr.docChanged ? Decoration.set([titleLine.range(tr.state.doc.line(1).from)]) : deco,
  provide: (f) => EditorView.decorations.from(f),
});

export interface EditorHandle {
  focus(): void;
  /** Opens find (Ctrl+F) or find and replace (Ctrl+H). */
  find(replace: boolean): void;
  destroy(): void;
}

/** Minimal CodeMirror: history, keymap, wrapping, tasks; markdown loads lazily. */
export function createEditor(
  parent: HTMLElement,
  doc: string,
  onChange: (doc: string) => void,
): EditorHandle {
  const language = new Compartment();
  let destroyed = false;

  const view = new EditorView({
    parent,
    state: EditorState.create({
      doc,
      extensions: [
        history(),
        // CodeMirror's own cursor, so themes can make it a block (Terminal, Retro).
        drawSelection({ cursorBlinkRate: 1000 }),
        theme,
        EditorView.lineWrapping,
        EditorView.contentAttributes.of({ spellcheck: 'true', 'aria-label': 'Note text' }),
        placeholder('First line is the title. Type [] for a task.'),
        tasks,
        title,
        search({ top: true }),
        keymap.of([
          ...taskKeymap,
          { key: 'Mod-h', run: (v) => openFind(v, true), scope: 'editor search-panel' },
          ...searchKeymap,
          ...defaultKeymap,
          ...historyKeymap,
          indentWithTab,
        ]),
        language.of([]),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) onChange(u.state.doc.toString());
        }),
      ],
    }),
  });

  import('./markdown').then(({ markdownSupport }) => {
    if (!destroyed) view.dispatch({ effects: language.reconfigure(markdownSupport) });
  });

  return {
    focus: () => view.focus(),
    find: (replace) => void openFind(view, replace),
    destroy: () => {
      destroyed = true;
      view.destroy();
    },
  };
}
