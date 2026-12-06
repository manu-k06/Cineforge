import React, { useEffect, useId, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Check, ChevronDown } from 'lucide-react'

export default function CustomSelect({
  value,
  options = [],
  onChange,
  disabled = false,
  ariaLabel,
  placeholder = 'Select...',
  style,
  buttonClassName = '',
}) {
  const [isOpen, setIsOpen] = useState(false)
  const [activeIndex, setActiveIndex] = useState(0)
  const [menuStyle, setMenuStyle] = useState({})

  const triggerRef = useRef(null)
  const menuRef = useRef(null)
  const baseId = useId()
  const listboxId = `${baseId}-listbox`

  const selectedIndex = options.findIndex((o) => String(o.value) === String(value))
  const selectedOption = selectedIndex >= 0 ? options[selectedIndex] : null

  const updatePosition = () => {
    const trigger = triggerRef.current
    if (!trigger) return
    const rect = trigger.getBoundingClientRect()
    const viewportH = window.innerHeight
    const viewportW = window.innerWidth
    const estimatedH = Math.min(240, options.length * 36 + 12)
    const spaceBelow = viewportH - rect.bottom - 10
    const spaceAbove = rect.top - 10
    const openUpward = spaceBelow < estimatedH && spaceAbove > spaceBelow

    const width = Math.max(rect.width, 140)
    const left = Math.min(Math.max(8, rect.left), Math.max(8, viewportW - width - 8))
    const maxHeight = Math.max(120, Math.min(240, openUpward ? spaceAbove : spaceBelow))

    setMenuStyle({
      position: 'fixed',
      left: `${left}px`,
      width: `${width}px`,
      maxHeight: `${maxHeight}px`,
      ...(openUpward
        ? { bottom: `${viewportH - rect.top + 6}px`, top: 'auto' }
        : { top: `${rect.bottom + 6}px`, bottom: 'auto' }),
    })
  }

  useLayoutEffect(() => {
    if (!isOpen) return
    updatePosition()
    setActiveIndex(selectedIndex >= 0 ? selectedIndex : 0)
  }, [isOpen])

  useEffect(() => {
    if (!isOpen) return

    const handlePointerDown = (e) => {
      if (
        triggerRef.current?.contains(e.target) ||
        menuRef.current?.contains(e.target)
      ) {
        return
      }
      setIsOpen(false)
    }

    const handleReposition = () => updatePosition()

    document.addEventListener('mousedown', handlePointerDown)
    window.addEventListener('resize', handleReposition)
    window.addEventListener('scroll', handleReposition, true)
    return () => {
      document.removeEventListener('mousedown', handlePointerDown)
      window.removeEventListener('resize', handleReposition)
      window.removeEventListener('scroll', handleReposition, true)
    }
  }, [isOpen])

  const commitSelection = (idx) => {
    const opt = options[idx]
    if (!opt) return
    if (onChange) onChange(opt.value)
    setIsOpen(false)
    triggerRef.current?.focus()
  }

  const handleKeyDown = (e) => {
    if (disabled || options.length === 0) return

    if (!isOpen) {
      if (
        e.key === 'Enter' ||
        e.key === ' ' ||
        e.key === 'ArrowDown' ||
        e.key === 'ArrowUp'
      ) {
        e.preventDefault()
        setIsOpen(true)
      }
      return
    }

    switch (e.key) {
      case 'ArrowDown':
        e.preventDefault()
        setActiveIndex((prev) => (prev + 1) % options.length)
        break
      case 'ArrowUp':
        e.preventDefault()
        setActiveIndex((prev) => (prev - 1 + options.length) % options.length)
        break
      case 'Home':
        e.preventDefault()
        setActiveIndex(0)
        break
      case 'End':
        e.preventDefault()
        setActiveIndex(options.length - 1)
        break
      case 'Enter':
      case ' ':
        e.preventDefault()
        commitSelection(activeIndex)
        break
      case 'Escape':
        e.preventDefault()
        e.stopPropagation()
        setIsOpen(false)
        triggerRef.current?.focus()
        break
      case 'Tab':
        setIsOpen(false)
        break
      default:
        break
    }
  }

  const activeOptionId =
    isOpen && options[activeIndex] ? `${baseId}-opt-${activeIndex}` : undefined

  const menu = isOpen ? (
    <div
      ref={menuRef}
      id={listboxId}
      role="listbox"
      aria-label={ariaLabel}
      className="custom-select-menu"
      style={menuStyle}
    >
      {options.map((opt, idx) => {
        const isSelected = String(opt.value) === String(value)
        const isActive = idx === activeIndex
        return (
          <button
            key={String(opt.value)}
            id={`${baseId}-opt-${idx}`}
            type="button"
            role="option"
            aria-selected={isSelected}
            className={`custom-select-option ${isSelected ? 'is-selected' : ''} ${
              isActive ? 'is-active' : ''
            }`}
            onMouseEnter={() => setActiveIndex(idx)}
            onClick={() => commitSelection(idx)}
          >
            <span className="custom-select-option-label">{opt.label}</span>
            {isSelected && <Check size={14} className="custom-select-check" aria-hidden="true" />}
          </button>
        )
      })}
    </div>
  ) : null

  return (
    <>
      <button
        ref={triggerRef}
        type="button"
        role="combobox"
        disabled={disabled}
        aria-label={ariaLabel}
        aria-haspopup="listbox"
        aria-expanded={isOpen}
        aria-controls={listboxId}
        aria-activedescendant={activeOptionId}
        className={`custom-select-trigger ${isOpen ? 'is-open' : ''} ${buttonClassName}`}
        style={style}
        onClick={() => !disabled && setIsOpen((prev) => !prev)}
        onKeyDown={handleKeyDown}
      >
        <span className="custom-select-value">
          {selectedOption ? selectedOption.label : placeholder}
        </span>
        <ChevronDown
          size={15}
          className={`custom-select-chevron ${isOpen ? 'is-open' : ''}`}
          aria-hidden="true"
        />
      </button>
      {typeof document !== 'undefined' ? createPortal(menu, document.body) : menu}
    </>
  )
}
