import { settingsHref, type SettingsSection } from "../../app/routes";
import { PageHeading } from "../../shared/ui/PageHeading";
import { AccountSection } from "../account/AccountSection";
import { CategoriesSection } from "../categories/CategoriesSection";
import { ConnectionsSection } from "./ConnectionsSection";
import { PreferencesSection } from "./PreferencesSection";

const SECTIONS: { value: SettingsSection; label: string }[] = [
  { value: "preferences", label: "Preferences" },
  { value: "account", label: "Account" },
  { value: "categories", label: "Categories" },
  { value: "connections", label: "Connections" },
];

export function SettingsPage({ section }: { section: SettingsSection }) {
  return (
    <>
      <PageHeading
        eyebrow="Make it yours"
        title="Settings"
        jp="設定"
        lead="Your account, notifications, categories and connected services."
      />
      <div className="grid settings-grid">
        <nav className="settings-nav" aria-label="Settings sections">
          {SECTIONS.map((s) => (
            <a
              key={s.value}
              href={settingsHref(s.value)}
              aria-current={s.value === section ? "page" : undefined}
            >
              {s.label}
            </a>
          ))}
        </nav>
        <div>
          {section === "preferences" && <PreferencesSection />}
          {section === "account" && <AccountSection />}
          {section === "categories" && <CategoriesSection />}
          {section === "connections" && <ConnectionsSection />}
        </div>
      </div>
    </>
  );
}
