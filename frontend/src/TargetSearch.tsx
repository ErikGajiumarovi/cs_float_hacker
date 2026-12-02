import { type KeyboardEvent, useEffect, useId, useMemo, useRef, useState } from 'react'

type SearchSkin = { id: string; name: string; collection_name: string }

function normalize(text: string) {
  return text.normalize('NFKD').toLowerCase().replace(/\p{M}/gu, '').replace(/[^\p{L}\p{N}]+/gu, ' ').trim()
}

export function TargetSearch({ skins, selected, query, onQueryChange, onSelect }: {
  skins: SearchSkin[]
  selected: SearchSkin | undefined
  query: string | null
  onQueryChange: (query: string | null) => void
  onSelect: (id: string) => void
}) {
  const id = useId()
  const listId = `${id}-results`
  const input = useRef<HTMLInputElement>(null)
  const activeOption = useRef<HTMLLIElement>(null)
  const [open, setOpen] = useState(false)
  const [activeIndex, setActiveIndex] = useState(-1)

  const indexed = useMemo(() => [...skins]
    .sort((left, right) => left.name.localeCompare(right.name) || left.collection_name.localeCompare(right.collection_name))
    .map(skin => {
      const name = normalize(skin.name)
      const collection = normalize(skin.collection_name)
      return { skin, name, collection, compactName: name.replaceAll(' ', ''), compactCollection: collection.replaceAll(' ', '') }
    }), [skins])

  const results = useMemo(() => {
    const normalized = normalize(query ?? '')
    if (!normalized) return indexed.map(item => item.skin)
    const terms = normalized.split(' ')
    const matches = indexed.filter(({ name, collection, compactName, compactCollection }) => terms.every(term =>
      name.includes(term) || collection.includes(term) || compactName.includes(term) || compactCollection.includes(term),
    ))
    const rank = ({ name, compactName }: typeof indexed[number]) => {
      if (name === normalized || compactName === normalized) return 0
      if (name.startsWith(normalized)) return 1
      if (terms.every(term => compactName.includes(term))) return 2
      return 3
    }
    return matches.sort((left, right) => rank(left) - rank(right)).map(item => item.skin)
  }, [indexed, query])

  useEffect(() => {
    activeOption.current?.scrollIntoView?.({ block: 'nearest' })
  }, [activeIndex, results])

  function hide() {
    setOpen(false)
    setActiveIndex(-1)
  }

  function show() {
    if (open) return
    setOpen(true)
    setActiveIndex(query ? 0 : -1)
  }

  function close() {
    hide()
    onQueryChange(null)
  }

  function select(skin: SearchSkin) {
    onSelect(skin.id)
    close()
  }

  function updateQuery(value: string) {
    onQueryChange(value)
    setOpen(true)
    setActiveIndex(0)
  }

  function handleKeyDown(event: KeyboardEvent<HTMLInputElement>) {
    if (event.nativeEvent.isComposing) return
    if (!open && event.key.length === 1 && !event.metaKey && !event.ctrlKey && !event.altKey) {
      event.preventDefault()
      updateQuery(event.key)
      return
    }
    switch (event.key) {
      case 'ArrowDown':
      case 'ArrowUp': {
        event.preventDefault()
        setOpen(true)
        if (!results.length) return
        const step = event.key === 'ArrowDown' ? 1 : -1
        const start = step > 0 ? 0 : results.length - 1
        setActiveIndex(index => index < 0 ? start : (index + step + results.length) % results.length)
        break
      }
      case 'Enter':
        event.preventDefault()
        if (!open) show()
        else if (results[activeIndex]) select(results[activeIndex])
        break
      case 'Escape':
        if (open || query) {
          event.preventDefault()
          event.stopPropagation()
          close()
        }
        break
    }
  }

  return <div className="target-search">
    <label htmlFor={id}>Целевой скин</label>
    <div className="search-field">
      <span className="search-icon" aria-hidden="true" />
      <input
        ref={input}
        id={id}
        role="combobox"
        aria-autocomplete="list"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && results[activeIndex] ? `${listId}-${activeIndex}` : undefined}
        value={query ?? (open ? '' : selected?.name ?? '')}
        placeholder={skins.length ? 'Скин, оружие или коллекция' : 'Нет доступных целей'}
        autoComplete="off"
        spellCheck={false}
        disabled={!skins.length}
        onFocus={show}
        onClick={show}
        onBlur={event => {
          if (!event.currentTarget.parentElement?.contains(event.relatedTarget)) {
            hide()
            if (!query?.trim()) onQueryChange(null)
          }
        }}
        onChange={event => updateQuery(event.target.value)}
        onKeyDown={handleKeyDown}
      />
      {query && <button type="button" className="search-clear" aria-label="Очистить запрос" tabIndex={-1}
        onMouseDown={event => event.preventDefault()}
        onBlur={event => { if (event.relatedTarget !== input.current) hide() }}
        onClick={() => { updateQuery(''); input.current?.focus() }}>×</button>}
    </div>
    {open && <div className="search-popup">
      {!results.length && <p role="status">Совпадений нет. Попробуйте другое название или коллекцию.</p>}
      <ul id={listId} className="search-options" role="listbox" aria-label="Доступные целевые скины">
        {results.map((skin, index) => <li key={skin.id} id={`${listId}-${index}`} role="option"
          className={index === activeIndex ? 'search-option active' : 'search-option'}
          ref={index === activeIndex ? activeOption : undefined}
          aria-selected={index === activeIndex}
          onMouseDown={event => event.preventDefault()} onClick={() => select(skin)}>
          <strong>{skin.name}</strong>
          <span>{skin.collection_name}</span>
          {skin.id === selected?.id && <span className="search-selected" aria-label="Текущий скин">✓</span>}
        </li>)}
      </ul>
    </div>}
  </div>
}
