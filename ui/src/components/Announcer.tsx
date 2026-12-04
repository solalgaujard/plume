/**
 * Screen-reader announcements (AccessibilityNotification.Announcement in the Swift app): one polite live region
 * shared by the whole window.
 */
import { useEffect, useState } from 'react';

let push: ((text: string) => void) | null = null;

export function announce(text: string): void {
  push?.(text);
}

export function Announcer() {
  const [text, setText] = useState('');
  useEffect(() => {
    push = (t) => {
      // Clearing first makes the same text be read again.
      setText('');
      requestAnimationFrame(() => setText(t));
    };
    return () => {
      push = null;
    };
  }, []);
  return (
    <div className="sr-only" role="status" aria-live="polite">
      {text}
    </div>
  );
}
