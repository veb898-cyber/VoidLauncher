import type { CSSProperties } from 'react';
import { projectAuthor } from '../../lib/contentProviders';
import { useT } from '../../lib/i18n';

interface Props {
  author?: string | null;
  /** Render as a separate line under the description/downloads. */
  block?: boolean;
  style?: CSSProperties;
}

/**
 * CurseForge project author. Rendered only when the provider supplied a
 * non-blank name; Modrinth results leave `author` unset, so their layout is
 * unchanged.
 */
export function ProjectAuthor({ author, block = false, style }: Props) {
  const t = useT();
  const name = projectAuthor(author);
  if (!name) return null;
  const text = t('content.by_author', { author: name });
  if (block) {
    return (
      <p
        style={{
          margin: '2px 0 0',
          fontSize: 'var(--font-size-xs)',
          color: 'var(--text-tertiary)',
          ...style,
        }}
      >
        {text}
      </p>
    );
  }
  return <span style={style}>{text}</span>;
}
