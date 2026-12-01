import { notify } from "../backend";

/** Best-effort OS notification for news the user needs while they're in
 * another app. The backend shows it (`scribe_desktop::notify`, with Scribe's
 * name and icon); this silently no-ops when the system cannot show one.
 * Callers that honor the in-app notifications setting check it first. */
export async function notifyOutsideApp(title: string, body: string) {
  try {
    await notify(title, body);
  } catch {
    // Notifications can be unavailable on this system; fail quietly.
  }
}
