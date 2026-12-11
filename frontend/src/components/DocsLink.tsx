import { mdiOpenInNew } from '@mdi/js';
import { MdiIcon } from './MdiIcon';
import styles from './DocsLink.module.css';

/** Where the guides in docs/ are published. */
export const DOCS_URL = 'https://github.com/leardev/mikronet/blob/main/docs';

/** "Learn more" link to a guide in docs/ (e.g. `authentication.md` or `settings.md#modules`), in a new tab. */
export function DocsLink({ page, topic }: { page: string; topic: string }) {
  return (
    <a className={styles.link} href={`${DOCS_URL}/${page}`} target="_blank" rel="noopener noreferrer">
      Learn more<span className="sr-only"> about {topic} (opens in a new tab)</span>
      <MdiIcon path={mdiOpenInNew} size={12} />
    </a>
  );
}
