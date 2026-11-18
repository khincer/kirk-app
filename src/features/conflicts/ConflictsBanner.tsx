export function ConflictsBanner({ count }: { count: number }) {
  const text =
    count === 1
      ? "1 change from another device needs your decision before it can sync."
      : `${count} changes from another device need your decision before they can sync.`;
  return (
    <aside className="banner" aria-label="Unresolved conflicts">
      <p>{text}</p>
      <a className="button" href="#/conflicts">
        Review conflicts
      </a>
    </aside>
  );
}
