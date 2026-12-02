import { defaultKeymap, history, historyKeymap } from "@codemirror/commands";
import { yaml as yamlLang } from "@codemirror/lang-yaml";
import { defaultHighlightStyle, syntaxHighlighting } from "@codemirror/language";
import { MergeView } from "@codemirror/merge";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap, lineNumbers } from "@codemirror/view";
import { useEffect, useRef } from "react";

export function YamlCodeEditor({
  value,
  onChange,
  readOnly = false,
  heightClass = "h-80"
}: {
  value: string;
  onChange?: (next: string) => void;
  readOnly?: boolean;
  heightClass?: string;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);
  const viewRef = useRef<EditorView | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;

  useEffect(() => {
    const parent = containerRef.current;
    if (!parent) {
      return;
    }

    const state = EditorState.create({
      doc: value,
      extensions: [
        lineNumbers(),
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap]),
        yamlLang(),
        syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
        EditorState.readOnly.of(readOnly),
        EditorView.lineWrapping,
        EditorView.updateListener.of((update) => {
          if (update.docChanged && onChangeRef.current) {
            onChangeRef.current(update.state.doc.toString());
          }
        })
      ]
    });

    const view = new EditorView({ state, parent });
    viewRef.current = view;

    return () => {
      view.destroy();
      viewRef.current = null;
    };
  }, [readOnly]);

  useEffect(() => {
    const view = viewRef.current;
    if (!view) {
      return;
    }
    const current = view.state.doc.toString();
    if (current !== value) {
      view.dispatch({
        changes: { from: 0, to: current.length, insert: value }
      });
    }
  }, [value]);

  return (
    <div
      ref={containerRef}
      className={`overflow-hidden rounded-xl border border-[var(--loom-border)] ${heightClass}`}
    />
  );
}

export function YamlMergeViewer({
  leftDoc,
  rightDoc,
  heightClass = "h-64"
}: {
  leftDoc: string;
  rightDoc: string;
  heightClass?: string;
}) {
  const containerRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    const parent = containerRef.current;
    if (!parent) {
      return;
    }

    const view = new MergeView({
      parent,
      a: {
        doc: leftDoc,
        extensions: [
          lineNumbers(),
          yamlLang(),
          syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
          EditorState.readOnly.of(true)
        ]
      },
      b: {
        doc: rightDoc,
        extensions: [
          lineNumbers(),
          yamlLang(),
          syntaxHighlighting(defaultHighlightStyle, { fallback: true }),
          EditorState.readOnly.of(true)
        ]
      }
    });

    return () => {
      view.destroy();
    };
  }, [leftDoc, rightDoc]);

  return (
    <div
      ref={containerRef}
      className={`overflow-auto rounded-xl border border-[var(--loom-border)] bg-[var(--loom-surface-subtle)] ${heightClass}`}
    />
  );
}
