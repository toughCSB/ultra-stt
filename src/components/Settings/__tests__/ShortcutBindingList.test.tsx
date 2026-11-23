import { cleanup, fireEvent, render, screen } from '@testing-library/react'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { ShortcutBindingList } from '../ShortcutBindingList'
import * as tauri from '../../../lib/tauri'

vi.mock('../../../lib/tauri', () => ({
  pauseHotkey: vi.fn().mockResolvedValue(undefined),
  resumeHotkey: vi.fn().mockResolvedValue(undefined),
}))

vi.mock('react-i18next', () => ({
  useTranslation: () => ({
    t: (key: string) =>
      ({
        'settings.pressKeyCombination': 'Press a key combination...',
        'settings.clickToConfirm': 'Click to confirm',
        'settings.shortcutAdd': 'Add shortcut',
        'settings.shortcutRemove': 'Remove shortcut',
        'settings.shortcutManage': 'Manage shortcut',
        'settings.shortcutMakePrimary': 'Make primary',
        'settings.shortcutPrimary': 'Primary',
        'settings.shortcutMax': 'Up to three shortcuts',
        'settings.hotkeyConflict': 'Shortcut conflict',
        'common.cancel': 'Cancel',
      })[key] || key,
  }),
}))

const ctrlSlash = { primary: '/', modifiers: ['Ctrl'] }
const f8 = { primary: 'F8', modifiers: [] }
const f9 = { primary: 'F9', modifiers: [] }

describe('ShortcutBindingList', () => {
  beforeEach(() => vi.clearAllMocks())
  afterEach(cleanup)

  it('keeps a single required binding visually quiet', () => {
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={vi.fn()}
      />,
    )

    expect(screen.queryByText('Primary')).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Manage shortcut' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: 'Remove shortcut' })).not.toBeInTheDocument()
    expect(screen.queryByRole('button', { name: /Move shortcut/ })).not.toBeInTheDocument()
  })

  it('resumes the saved shortcut when the user switches to another app during capture', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'F8', code: 'F8' })
    fireEvent(window, new Event('blur'))
    expect(tauri.resumeHotkey).toHaveBeenCalledTimes(1)
    expect(screen.getByRole('button', { name: 'Ctrl+/' })).toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('starts capture immediately and provides an explicit cancel action', () => {
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={vi.fn()}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'Add shortcut' }))

    expect(screen.getByRole('button', { name: 'Press a key combination...' })).toBeInTheDocument()
    expect(screen.getByRole('button', { name: 'Cancel' })).toBeInTheDocument()
    expect(screen.queryByRole('button', { name: '—' })).not.toBeInTheDocument()

    fireEvent.click(screen.getByRole('button', { name: 'Cancel' }))
    expect(
      screen.queryByRole('button', { name: 'Press a key combination...' }),
    ).not.toBeInTheDocument()
  })

  it('adds bindings up to three and disables a fourth', () => {
    const onChange = vi.fn()
    const { rerender } = render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[{ value: 'F8', label: 'F8' }]}
        onChange={onChange}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'Add shortcut' }))
    fireEvent.click(screen.getByRole('button', { name: 'F8' }))
    expect(onChange).toHaveBeenCalledWith([ctrlSlash, f8])

    rerender(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash, f8, f9]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    expect(screen.getByRole('button', { name: 'Add shortcut' })).toBeDisabled()
    expect(screen.getByText('Up to three shortcuts')).toBeInTheDocument()
  })

  it('manages multiple bindings from one restrained menu', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash, f8]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )

    expect(screen.getAllByText('Primary')).toHaveLength(1)
    const manageButtons = screen.getAllByRole('button', { name: 'Manage shortcut' })
    expect(manageButtons).toHaveLength(2)

    fireEvent.click(manageButtons[1])
    fireEvent.click(screen.getByRole('button', { name: 'Make primary' }))
    expect(onChange).toHaveBeenCalledWith([f8, ctrlSlash])
  })

  it('allows optional roles to remove their final binding', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="ask"
        label="Ask"
        bindings={[f8]}
        otherBindings={[]}
        required={false}
        specialOptions={[]}
        onChange={onChange}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'Manage shortcut' }))
    fireEvent.click(screen.getByRole('button', { name: 'Remove shortcut' }))
    expect(onChange).toHaveBeenCalledWith([])
  })

  it('rejects a captured shortcut already used by another role', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="ask"
        label="Ask"
        bindings={[f8]}
        otherBindings={[ctrlSlash]}
        required={false}
        specialOptions={[{ value: 'Ctrl+/', label: 'Ctrl + /' }]}
        onChange={onChange}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'F8' }))
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl + /' }))

    expect(screen.getByText('Shortcut conflict')).toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
    expect(tauri.resumeHotkey).toHaveBeenCalled()
  })

  it('resumes global hotkeys when capture is abandoned by unmounting', () => {
    const { unmount } = render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={vi.fn()}
      />,
    )

    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    expect(tauri.pauseHotkey).toHaveBeenCalled()

    unmount()

    expect(tauri.resumeHotkey).toHaveBeenCalled()
  })

  it.each([
    ['a', 'KeyA', 'A'],
    ['ㅁ', 'KeyA', 'A'],
    ['7', 'Digit7', '7'],
    ['/', 'Slash', '/'],
    ["'", 'Quote', "'"],
    ['\\', 'Backslash', '\\'],
    ['Home', 'Home', 'Home'],
    ['ArrowUp', 'ArrowUp', 'Up'],
    ['F8', 'F8', 'F8'],
  ])('records standalone %s without requiring a modifier', (key, code, primary) => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key, code })
    fireEvent.click(screen.getByRole('button', { name: primary }))
    expect(onChange).toHaveBeenCalledWith([{ primary, modifiers: [] }])
    expect(tauri.resumeHotkey).toHaveBeenCalled()
  })

  it('rejects a standalone key already used by another action', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[{ primary: 'A', modifiers: [] }]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'a', code: 'KeyA' })
    fireEvent.click(screen.getByRole('button', { name: 'A' }))
    expect(screen.getByText('Shortcut conflict')).toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it.each([
    ['Shift', 'ShiftLeft', 'LeftShift'],
    ['Control', 'ControlRight', 'RightCtrl'],
    ['Alt', 'AltLeft', 'LeftAlt'],
    ['Meta', 'MetaRight', 'RightMeta'],
  ])('records a clean %s keyup as %s', (key, code, primary) => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key, code })
    expect(onChange).not.toHaveBeenCalled()
    fireEvent.keyUp(window, { key, code })
    fireEvent.click(screen.getByRole('button', { name: primary }))
    expect(onChange).toHaveBeenCalledWith([{ primary, modifiers: [] }])
  })

  it('does not record a modifier used with Ctrl+C', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlLeft', ctrlKey: true })
    fireEvent.keyDown(window, { key: 'c', code: 'KeyC', ctrlKey: true })
    fireEvent.keyUp(window, { key: 'c', code: 'KeyC', ctrlKey: true })
    fireEvent.keyUp(window, { key: 'Control', code: 'ControlLeft' })
    expect(screen.queryByRole('button', { name: 'LeftCtrl' })).not.toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('does not record a modifier pressed while another key is held', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'a', code: 'KeyA' })
    fireEvent.keyDown(window, { key: 'Shift', code: 'ShiftLeft', shiftKey: true })
    fireEvent.keyUp(window, { key: 'Shift', code: 'ShiftLeft' })
    expect(screen.queryByRole('button', { name: 'LeftShift' })).not.toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('rejects a side key when its generic modifier is already assigned', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[{ primary: 'Ctrl', modifiers: [] }]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'Control', code: 'ControlRight' })
    fireEvent.keyUp(window, { key: 'Control', code: 'ControlRight' })
    fireEvent.click(screen.getByRole('button', { name: 'RightCtrl' }))
    expect(screen.getByText('Shortcut conflict')).toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })

  it('reports unsupported keys instead of silently ignoring them', () => {
    const onChange = vi.fn()
    render(
      <ShortcutBindingList
        role="dictation"
        label="Dictate"
        bindings={[ctrlSlash]}
        otherBindings={[]}
        required
        specialOptions={[]}
        onChange={onChange}
      />,
    )
    fireEvent.click(screen.getByRole('button', { name: 'Ctrl+/' }))
    fireEvent.keyDown(window, { key: 'Unidentified' })
    expect(screen.getByText('settings.hotkeyInvalid')).toBeInTheDocument()
    expect(onChange).not.toHaveBeenCalled()
  })
})
