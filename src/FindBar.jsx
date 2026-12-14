import React, { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { ChevronDown, ChevronUp, Replace, X } from 'lucide-react';

export default function FindBar({ editor, tab, request, close }) {
  const input = useRef(null);
  const [query, setQuery] = useState('');
  const [replacement, setReplacement] = useState('');
  const [exact, setExact] = useState(false);
  const [expanded, setExpanded] = useState(request.mode === 'replace');
  const [selection, setSelection] = useState({ index: 0, reveal: false });
  const [hits, setHits] = useState([]);
  const current = hits.length ? selection.index % hits.length : 0;
  const move = by => {
    if (hits.length) setSelection({ index: (current + by + hits.length) % hits.length, reveal: true });
  };
  useLayoutEffect(() => {
    if (request.step && hits.length) return move(request.step);
    if (request.mode === 'replace') setExpanded(true);
    input.current?.select();
    input.current?.focus();
  }, [request]);
  useEffect(() => {
    const ed = editor();
    setSelection({ index: 0, reveal: false });
    return () => ed?.highlight([], 0);
  }, [tab.key, tab.loadKey]);
  // Edits invalidate the ranges but must leave the viewport at the caret.
  // Only an explicit Find or Replace command asks to reveal the current hit.
  const lastSelection = useRef(null);
  useEffect(() => {
    const ed = editor();
    const ranges = ed?.find(query, exact) || [];
    const reveal = selection.reveal && lastSelection.current !== selection;
    lastSelection.current = selection;
    ed?.highlight(ranges, ranges.length ? selection.index % ranges.length : 0, reveal);
    setHits(ranges);
  }, [query, exact, tab.body, tab.key, tab.loadKey, selection]);
  const replace = all => {
    if (!hits.length) return;
    const ed = editor();
    const fresh = ed.find(query, exact);
    if (!fresh[current]) return;
    const end = fresh[current].from + replacement.length;
    ed.replace(all ? fresh : [fresh[current]], replacement);
    const updated = ed.find(query, exact);
    setSelection({ index: all ? 0 : Math.max(0, updated.findIndex(hit => hit.from >= end)), reveal: true });
    input.current?.focus();
  };
  return <section className="find-bar" role="search" aria-label="Find in note" onKeyDown={e => {
    if (e.nativeEvent.isComposing) return;
    if (e.key === 'Escape') { e.preventDefault(); close(); }
    if (e.key === 'Enter') { e.preventDefault(); if (e.target === input.current) move(e.shiftKey ? -1 : 1); else if (e.target.tagName === 'INPUT') replace(e.metaKey); else e.target.click(); }
  }}>
    <div>
      <button aria-label="Show replacement" aria-pressed={expanded} onClick={() => setExpanded(!expanded)}><Replace size={15}/></button>
      <input ref={input} aria-label="Find" placeholder="Find in note" value={query} onChange={e => { setSelection({ index: 0, reveal: true }); setQuery(e.target.value); }} />
      <small role="status">{query ? hits.length ? (current + 1) + ' / ' + hits.length : 'No hits' : ''}</small>
      <button aria-label="Match case" title="Match case" aria-pressed={exact} onClick={() => { setExact(!exact); setSelection({ index: 0, reveal: true }); }}>Aa</button>
      <button aria-label="Previous match" disabled={!hits.length} onClick={() => move(-1)}><ChevronUp size={15}/></button>
      <button aria-label="Next match" disabled={!hits.length} onClick={() => move(1)}><ChevronDown size={15}/></button>
      <button aria-label="Close find" onClick={close}><X size={14}/></button>
    </div>
    {expanded && <div>
      <input aria-label="Replacement" placeholder="Replace with" value={replacement} onChange={e => setReplacement(e.target.value)} />
      <button disabled={!hits.length} onClick={() => replace(false)}>Replace</button>
      <button disabled={!hits.length} onClick={() => replace(true)}>Replace all</button>
    </div>}
  </section>;
}
