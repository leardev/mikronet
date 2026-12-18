import { mdiBellRingOutline, mdiCellphoneMessage, mdiLinkVariant, mdiMessageTextOutline } from '@mdi/js';
import { Button, Input, Select } from './ui';
import styles from './AlertsTab.module.css';
import { fieldId, selectMask } from './pushChannels';
import { ChannelHeader } from './ChannelHeader';

interface Props {
  values: Record<string, string>;
  set: (key: string, value: string) => void;
  expanded: string | null;
  toggle: (section: string) => void;
  onSave: () => void;
  onTest: (channel: string) => void;
  saving: boolean;
  testing: boolean;
  /** A validation error from the last save */
  fieldError?: { field: string; message: string };
}

/** ntfy, Gotify and Pushover settings, plus the address their messages link to. Rendered inside Channel Settings. */
export function PushServiceChannels({ values, set, expanded, toggle, onSave, onTest, saving, testing, fieldError }: Props) {
  const field = (key: string, label: string, extra: Partial<React.ComponentProps<typeof Input>> = {}) => (
    <Input
      id={fieldId(key)}
      label={label}
      value={values[key] ?? ''}
      onChange={e => set(key, e.target.value)}
      error={fieldError?.field === key ? fieldError.message : undefined}
      {...extra}
    />
  );
  const secret = (key: string, label: string, extra: Partial<React.ComponentProps<typeof Input>> = {}) =>
    field(key, label, { type: 'password', autoComplete: 'new-password', onFocus: selectMask, ...extra });
  const actions = (channel?: string) => (
    <div className={styles.channelActions}>
      <Button size="small" onClick={onSave} disabled={saving}>Save</Button>
      {channel && <Button size="small" variant="secondary" onClick={() => onTest(channel)} disabled={testing}>Test</Button>}
    </div>
  );
  const section = (id: string, icon: string, title: string, body: React.ReactNode) => (
    <div className={styles.channelSection}>
      <ChannelHeader icon={icon} title={title} expanded={expanded === id} onToggle={() => toggle(id)} />
      {expanded === id && <div className={styles.channelBody}>{body}</div>}
    </div>
  );
  const plainHttp = (key: string) => (values[key] ?? '').trim().toLowerCase().startsWith('http://');

  return (
    <>
      {section('ntfy', mdiBellRingOutline, 'ntfy', <>
        {field('alert.ntfy.url', 'Server URL', { placeholder: 'https://ntfy.sh' })}
        <span className={styles.hint}>Leave empty for the public server ntfy.sh. After changing the server, enter the topic, token and password again: they are only sent to the server they were saved for.</span>
        {secret('alert.ntfy.topic', 'Topic', { type: 'text', autoComplete: 'off', placeholder: 'e.g. mikronet-7f3k9q' })}
        <span className={styles.hint}>Anyone who knows the topic can read your alerts on a public server, so pick one that is hard to guess, and subscribe to it in the ntfy app. "***" means a topic is saved.</span>
        {secret('alert.ntfy.token', 'Access token (optional)')}
        {field('alert.ntfy.username', 'Username (optional)', { autoComplete: 'off' })}
        {secret('alert.ntfy.password', 'Password (optional)')}
        <span className={styles.hint}>Only for a server that requires sign-in: use an access token, or a username and password.</span>
        {plainHttp('alert.ntfy.url') && <span className={styles.hint}>This server address isn't encrypted: alerts and the token or password travel in plain text. Use this only on a trusted network.</span>}
        {actions('Ntfy')}
      </>)}

      {section('gotify', mdiMessageTextOutline, 'Gotify', <>
        {field('alert.gotify.url', 'Server URL', { placeholder: 'https://gotify.example.com' })}
        {secret('alert.gotify.token', 'Application token')}
        <span className={styles.hint}>In Gotify, create an application under Apps and copy its token. If you change the server, enter the token again.</span>
        {plainHttp('alert.gotify.url') && <span className={styles.hint}>This server address isn't encrypted: alerts and the token travel in plain text. Use this only on a trusted network.</span>}
        {actions('Gotify')}
      </>)}

      {section('pushover', mdiCellphoneMessage, 'Pushover', <>
        {secret('alert.pushover.userKey', 'User key')}
        {secret('alert.pushover.appToken', 'Application token')}
        <span className={styles.hint}>Your user key is on the Pushover dashboard. Create an application there to get its API token.</span>
        {field('alert.pushover.device', 'Device (optional)', { autoComplete: 'off', placeholder: 'All devices' })}
        <Select label="Critical alerts" value={values['alert.pushover.emergency'] === 'true' ? 'true' : 'false'} onChange={e => set('alert.pushover.emergency', e.target.value)}>
          <option value="false">High priority</option>
          <option value="true">Emergency: repeat every 5 minutes until acknowledged</option>
        </Select>
        <span className={styles.hint}>Emergency alerts repeat for up to an hour and can break through quiet hours.</span>
        {actions('Pushover')}
      </>)}

      {section('link', mdiLinkVariant, 'MikroNet address for message links', <>
        {field('alert.publicUrl', 'MikroNet address (optional)', { placeholder: 'https://mikronet.example.com' })}
        <span className={styles.hint}>Not a channel: ntfy, Gotify and Pushover messages link to the Problems page at this address. Leave empty to send messages without a link.</span>
        {actions()}
      </>)}
    </>
  );
}
