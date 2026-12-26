/** Screen title with the last words in a red block, as in the Veko mockup. */
export default function Title({ text, mark }: { text: string; mark: string }) {
  return (
    <h1 className="ui-display sh-title" tabIndex={-1}>
      {text} <span>{mark}</span>
    </h1>
  );
}
