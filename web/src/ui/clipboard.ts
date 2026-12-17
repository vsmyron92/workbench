// Copying text, where the Clipboard API exists and where it does not.

/**
 * Copy text; falls back to a hidden textarea where the Clipboard API is unavailable (plain
 * HTTP on a LAN, where `navigator.clipboard` is undefined). Whether the text was copied.
 */
export async function copyText(text: string): Promise<boolean> {
  try {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text)
      return true
    }
  } catch {
    /* fall through */
  }
  const back = document.activeElement as HTMLElement | null | undefined
  const ta = document.createElement('textarea')
  ta.value = text
  // Read-only: a phone opens no keyboard for it. iOS selects only with an explicit range.
  ta.readOnly = true
  ta.style.position = 'fixed'
  ta.style.opacity = '0'
  document.body.appendChild(ta)
  ta.select()
  ta.setSelectionRange?.(0, text.length)
  let ok = false
  try {
    ok = document.execCommand('copy')
  } catch {
    ok = false
  }
  ta.remove()
  back?.focus?.({ preventScroll: true })
  return ok
}
