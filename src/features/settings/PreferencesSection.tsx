import { useState } from "react";
import { useEnv } from "../../app/env";
import type { Preferences } from "../../shared/preferences/preferences";
import { Switch } from "../../shared/ui/Switch";
import { useToast } from "../../shared/ui/Toast";

const SETTINGS: { key: keyof Preferences; title: string; description: string }[] = [
  {
    key: "nativeNotifications",
    title: "Native notifications",
    description: "Show reminders on this device, even offline.",
  },
  {
    key: "windowsBackground",
    title: "Windows background delivery",
    description: "Keep daymark running in the tray so alerts arrive on time.",
  },
];

export function PreferencesSection() {
  const { preferences } = useEnv();
  const toast = useToast();
  const [values, setValues] = useState(() => preferences.load());

  function set(key: keyof Preferences, title: string, on: boolean) {
    const next = { ...values, [key]: on };
    setValues(next);
    preferences.save(next);
    toast(`${title} turned ${on ? "on" : "off"}`);
  }

  return (
    <section className="card" aria-labelledby="prefs-heading">
      <div className="card-head">
        <div>
          <h2 id="prefs-heading">Reminders and notifications</h2>
          <p>Choose how daymark keeps you in the loop.</p>
        </div>
      </div>
      <ul className="settings-list">
        {SETTINGS.map((s) => (
          <li key={s.key} className="setting">
            <div>
              <strong id={`pref-${s.key}`}>{s.title}</strong>
              <p id={`pref-${s.key}-desc`}>
                {s.description} <span className="pill tone-gray">Coming soon</span>
              </p>
            </div>
            <Switch
              checked={values[s.key]}
              onChange={(on) => set(s.key, s.title, on)}
              labelledBy={`pref-${s.key}`}
              describedBy={`pref-${s.key}-desc`}
            />
          </li>
        ))}
      </ul>
      <p className="hint section-note">
        These choices are saved on this device. Delivering alerts is not wired up yet.
      </p>
    </section>
  );
}
