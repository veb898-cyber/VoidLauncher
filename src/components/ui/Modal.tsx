import { type ReactNode, useEffect, useRef } from 'react';
import { createPortal } from 'react-dom';

/**
 * Open dialogs are ordered by the render pass that opened them, not by the
 * order their effects ran: a dialog rendered inside another dialog always
 * receives a higher number, while re-rendering a parent never changes its
 * place. Escape and the focus trap only react in the highest open dialog.
 */
let modalSequence = 0;
const openModalOrders = new Set<number>();

function topModalOrder(): number {
  let top = 0;
  for (const order of openModalOrders) {
    if (order > top) top = order;
  }
  return top;
}

interface ModalProps {
  open: boolean;
  onClose: () => void;
  title?: string;
  children: ReactNode;
  footer?: ReactNode;
  maxWidth?: number;
  /**
   * `bare` removes the dark, blurred backdrop. The dialog still floats
   * centered and click-outside / Escape still close it, but the page
   * behind remains fully visible and interactive-look (no dim, no blur).
   * Used by the Microsoft login card so the in-page dialog matches the
   * standalone "ВОЙТИ" page exactly.
   */
  bare?: boolean;
  /**
   * `fitContent` sizes the dialog to its content instead of capping it at
   * 85vh with an internal scrollbar. The dialog still falls back to a
   * scrollbar when it would exceed the viewport (max-height caps at the
   * viewport minus breathing room), so nothing gets clipped on short
   * windows. Used by the instance editor whose settings fit on screen.
   */
  fitContent?: boolean;
  /**
   * `growWithContent` lets the dialog take exactly the width its content needs
   * instead of a fixed one. Because the overlay centres the dialog, a wider
   * dialog grows half to the left and half to the right, so nothing ever sticks
   * out past the right edge of an otherwise fixed-width window.
   */
  growWithContent?: boolean;
  /**
   * `dense` trims the header/body/footer paddings. Used by tall dialogs (the
   * create wizard) that must fit short windows without needing their own
   * scrollbar — the content shrinks instead of the dialog scrolling.
   */
  dense?: boolean;
  /**
   * When false, Escape and a click on the backdrop do nothing. Used while an
   * operation cannot be cancelled safely (e.g. cache deletion in progress).
   */
  dismissible?: boolean;
}

export function Modal({ open, onClose, title, children, footer, maxWidth, bare, fitContent, growWithContent, dense, dismissible = true }: ModalProps) {
  const dialogRef = useRef<HTMLDivElement | null>(null);
  const wasOpen = useRef(false);
  const orderRef = useRef(0);

  // Assign the open order during render. Parent dialogs render before their
  // children, so a nested dialog is always above its parent. A later re-render
  // of the parent (for example a new onClose callback) keeps the same order.
  if (open && orderRef.current === 0) orderRef.current = ++modalSequence;
  if (!open && orderRef.current !== 0) orderRef.current = 0;

  useEffect(() => {
    if (!open) return;
    const order = orderRef.current;
    openModalOrders.add(order);
    return () => {
      openModalOrders.delete(order);
    };
  }, [open]);

  // Focus management tied to the `open` flag only: on show, move focus into
  // the dialog (without stealing it from an already-focused element inside,
  // e.g. an autoFocus input); on hide, restore focus to whatever had it
  // before the dialog opened.
  useEffect(() => {
    if (open && !wasOpen.current) {
      wasOpen.current = true;
      const previouslyFocused = document.activeElement as HTMLElement | null;
      requestAnimationFrame(() => {
        const el = dialogRef.current;
        if (el && !el.contains(document.activeElement)) {
          el.focus({ preventScroll: true });
        }
      });
      return () => {
        wasOpen.current = false;
        if (previouslyFocused && typeof previouslyFocused.focus === 'function') {
          try { previouslyFocused.focus({ preventScroll: true }); } catch { /* ignore */ }
        }
      };
    }
  }, [open]);

  useEffect(() => {
    if (!open) return;
    const focusableSelector = [
      'a[href]',
      'button:not([disabled])',
      'textarea:not([disabled])',
      'input:not([disabled])',
      'select:not([disabled])',
      '[tabindex]:not([tabindex="-1"])',
    ].join(',');

    const isTopmostDialog = () => orderRef.current > 0 && orderRef.current === topModalOrder();

    const handler = (e: KeyboardEvent) => {
      // A lower dialog that handles the key first marks the event handled.
      // This prevents a second dialog from closing after the top one already
      // unmounted during the same key dispatch.
      if (e.defaultPrevented) return;
      // Stacked dialogs each listen on window; let only the top one react.
      if (!isTopmostDialog()) return;
      if (e.key === 'Escape') {
        if (!dismissible) {
          e.preventDefault();
          return;
        }
        e.preventDefault();
        onClose();
        return;
      }
      if (e.key !== 'Tab') return;

      const root = dialogRef.current;
      if (!root) return;
      const focusable = Array.from(root.querySelectorAll<HTMLElement>(focusableSelector)).filter(
        (el) =>
          !el.hasAttribute('disabled') &&
          el.getAttribute('aria-hidden') !== 'true' &&
          el.getClientRects().length > 0
      );
      if (focusable.length === 0) {
        e.preventDefault();
        root.focus({ preventScroll: true });
        return;
      }

      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      const active = document.activeElement;
      const inside = active instanceof Node && root.contains(active);

      if (e.shiftKey) {
        if (!inside || active === first || active === root) {
          e.preventDefault();
          last.focus({ preventScroll: true });
        }
      } else if (!inside || active === root || active === last) {
        e.preventDefault();
        first.focus({ preventScroll: true });
      }
    };

    window.addEventListener('keydown', handler);
    return () => window.removeEventListener('keydown', handler);
  }, [open, onClose, dismissible]);

  if (!open) return null;

  // Portaled to <body>: any ancestor with backdrop-filter/transform/filter
  // (e.g. the instance list pane in the liquid-glass theme) would otherwise
  // become the containing block for this fixed-position overlay and trap the
  // dialog inside that pane instead of centering it on the window.
  return createPortal(
    <div
      className={bare ? 'modal-overlay modal-overlay--bare' : 'modal-overlay'}
      onClick={dismissible ? onClose : undefined}
    >
      <div
        ref={dialogRef}
        role="dialog"
        aria-modal="true"
        aria-label={title || undefined}
        tabIndex={-1}
        className={`modal animate-slide-up${fitContent ? ' modal--fit' : ''}${growWithContent ? ' modal--content' : ''}${dense ? ' modal--dense' : ''}`}
        onClick={(e) => e.stopPropagation()}
        style={maxWidth ? { maxWidth } : undefined}
      >
        <div className="modal__scroll">
          {title && (
            <div className="modal__header">
              <h2 className="modal__title">{title}</h2>
            </div>
          )}
          <div className="modal__body">{children}</div>
          {footer && <div className="modal__footer">{footer}</div>}
        </div>
      </div>
    </div>,
    document.body
  );
}
