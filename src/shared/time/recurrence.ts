import type { Recurrence, Weekday } from "../api/types";

export const WEEKDAYS: { value: Weekday; short: string; long: string }[] = [
  { value: "mon", short: "Mon", long: "Monday" },
  { value: "tue", short: "Tue", long: "Tuesday" },
  { value: "wed", short: "Wed", long: "Wednesday" },
  { value: "thu", short: "Thu", long: "Thursday" },
  { value: "fri", short: "Fri", long: "Friday" },
  { value: "sat", short: "Sat", long: "Saturday" },
  { value: "sun", short: "Sun", long: "Sunday" },
];

export const MONTHS = [
  "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

export function ordinal(n: number): string {
  const tens = n % 100;
  if (tens >= 11 && tens <= 13) return `${n}th`;
  switch (n % 10) {
    case 1:
      return `${n}st`;
    case 2:
      return `${n}nd`;
    case 3:
      return `${n}rd`;
    default:
      return `${n}th`;
  }
}

/** Short English description, e.g. "Every month on the 31st". */
export function recurrenceSummary(recurrence: Recurrence | null | undefined): string {
  if (!recurrence) return "Does not repeat";
  let text: string;
  switch (recurrence.frequency) {
    case "daily":
      text = "Every day";
      break;
    case "weekly": {
      const days = WEEKDAYS.filter((d) => recurrence.weekdays.includes(d.value)).map(
        (d) => d.short,
      );
      text = `Every week on ${days.join(", ")}`;
      break;
    }
    case "monthly":
      text = `Every month on the ${ordinal(recurrence.day)}`;
      break;
    case "yearly":
      text = `Every year on ${MONTHS[recurrence.month - 1]} ${recurrence.day}`;
      break;
  }
  return recurrence.until ? `${text}, until ${recurrence.until}` : text;
}
