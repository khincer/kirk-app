interface Props {
  checked: boolean;
  onChange: (checked: boolean) => void;
  /** id of the visible label text. */
  labelledBy: string;
  describedBy?: string;
}

/** On/off control: a button with role="switch", operable with Enter and Space. */
export function Switch({ checked, onChange, labelledBy, describedBy }: Props) {
  return (
    <button
      type="button"
      role="switch"
      className="switch"
      aria-checked={checked}
      aria-labelledby={labelledBy}
      aria-describedby={describedBy}
      onClick={() => onChange(!checked)}
    />
  );
}
