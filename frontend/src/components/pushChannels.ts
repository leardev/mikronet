/** Alert channels backed by push services: the backend's channel names and how the app shows them. */
export const PUSH_CHANNELS = ['Ntfy', 'Gotify', 'Pushover'] as const;
const LABELS: Record<string, string> = { Ntfy: 'ntfy' };
export const channelLabel = (channel: string) => LABELS[channel] ?? channel;

/** The collapsible section each setting is in, to open it on a validation error. */
const SECTION_OF: [prefix: string, section: string][] = [['alert.ntfy.', 'ntfy'], ['alert.gotify.', 'gotify'], ['alert.pushover.', 'pushover'], ['alert.publicUrl', 'link']];
export const pushSectionOf = (field: string) => SECTION_OF.find(([p]) => field.startsWith(p))?.[1];
export const fieldId = (key: string) => key.replace(/\./g, '-');

/** How the settings API shows a stored secret. */
export const MASK = '***';
/** Stored secrets are shown as a mask: typing replaces it as a whole. */
export const selectMask = (e: React.FocusEvent<HTMLInputElement>) => { if (e.target.value === MASK) e.target.select(); };
