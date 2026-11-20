/**
 * A vertical Japanese label in the Brush style (red Mincho). Always a real word matching its
 * section; hidden from screen readers because the English heading beside it carries the meaning.
 */
export function JpLabel({ text }: { text: string }) {
  return (
    <span className="jp-label" lang="ja" aria-hidden="true">
      {text}
    </span>
  );
}
