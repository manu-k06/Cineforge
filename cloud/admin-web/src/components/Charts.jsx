import React, { useState } from 'react'

export function Sparkline({ values = [], color = '#5b9cff', height = 28 }) {
  const clean = values.filter((v) => typeof v === 'number' && Number.isFinite(v))
  if (clean.length < 2) {
    return <div className="sparkline-empty" aria-hidden="true" />
  }

  const width = 96
  const max = Math.max(...clean, 1)
  const min = Math.min(...clean, 0)
  const span = Math.max(max - min, 1)

  const points = clean
    .map((v, i) => {
      const x = (i / (clean.length - 1)) * width
      const y = height - 4 - ((v - min) / span) * (height - 8)
      return `${x.toFixed(1)},${y.toFixed(1)}`
    })
    .join(' ')

  return (
    <svg
      className="sparkline-svg"
      viewBox={`0 0 ${width} ${height}`}
      width={width}
      height={height}
      aria-hidden="true"
    >
      <polyline
        fill="none"
        stroke={color}
        strokeWidth="1.75"
        strokeLinecap="round"
        strokeLinejoin="round"
        points={points}
      />
    </svg>
  )
}

export function ActiveUsersChart({ series = [], liveValue = 0, range = '24h', loading = false }) {
  const [hoverIdx, setHoverIdx] = useState(null)

  if (loading && series.length === 0) {
    return <div className="chart-skeleton" />
  }

  if (!series || series.length === 0) {
    return (
      <div className="chart-empty">
        <div className="chart-empty-title">No historical data yet</div>
        <div className="chart-empty-sub">
          Hourly active-user snapshots appear as desktop heartbeats arrive. Current live users:{' '}
          <strong>{liveValue}</strong>
        </div>
      </div>
    )
  }

  const W = 640
  const H = 210
  const pad = { top: 18, right: 16, bottom: 28, left: 36 }
  const innerW = W - pad.left - pad.right
  const innerH = H - pad.top - pad.bottom

  const values = series.map((s) => Number(s.active_users) || 0)
  const maxVal = Math.max(...values, liveValue, 4)

  const coords = series.map((pt, i) => {
    const x = pad.left + (series.length === 1 ? innerW / 2 : (i / (series.length - 1)) * innerW)
    const y = pad.top + innerH - ((Number(pt.active_users) || 0) / maxVal) * innerH
    return { x, y, pt }
  })

  const linePath = coords
    .map((c, i) => `${i === 0 ? 'M' : 'L'} ${c.x.toFixed(1)} ${c.y.toFixed(1)}`)
    .join(' ')

  const areaPath =
    coords.length > 1
      ? `${linePath} L ${coords[coords.length - 1].x.toFixed(1)} ${(pad.top + innerH).toFixed(1)} L ${coords[0].x.toFixed(1)} ${(pad.top + innerH).toFixed(1)} Z`
      : ''

  const yTicks = [0, Math.ceil(maxVal / 2), maxVal]
  const labelStep = Math.max(1, Math.ceil(series.length / 6))
  const hovered = hoverIdx !== null && coords[hoverIdx] ? coords[hoverIdx] : null

  return (
    <div className="chart-wrap">
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="chart-svg"
        role="img"
        aria-label={`Active users over ${range}`}
        onMouseLeave={() => setHoverIdx(null)}
      >
        <defs>
          <linearGradient id="activeUsersArea" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#5b9cff" stopOpacity="0.24" />
            <stop offset="100%" stopColor="#5b9cff" stopOpacity="0.01" />
          </linearGradient>
        </defs>

        {yTicks.map((tick, idx) => {
          const y = pad.top + innerH - (tick / maxVal) * innerH
          return (
            <g key={idx}>
              <line
                x1={pad.left}
                y1={y}
                x2={W - pad.right}
                y2={y}
                stroke="rgba(255,255,255,0.06)"
                strokeDasharray="3 3"
              />
              <text
                x={pad.left - 8}
                y={y + 4}
                textAnchor="end"
                fill="rgba(255,255,255,0.45)"
                fontSize="10"
              >
                {tick}
              </text>
            </g>
          )
        })}

        {areaPath && <path d={areaPath} fill="url(#activeUsersArea)" />}
        {coords.length > 1 && (
          <path
            d={linePath}
            fill="none"
            stroke="#5b9cff"
            strokeWidth="2"
            strokeLinecap="round"
            strokeLinejoin="round"
          />
        )}

        {coords.map((c, i) => {
          const isLast = i === coords.length - 1
          const isHovered = hoverIdx === i
          const showXLabel = i === 0 || isLast || i % labelStep === 0
          return (
            <g key={c.pt.bucket || i}>
              {showXLabel && (
                <text
                  x={c.x}
                  y={H - 8}
                  textAnchor="middle"
                  fill="rgba(255,255,255,0.45)"
                  fontSize="10"
                >
                  {c.pt.label}
                </text>
              )}
              {(isLast || isHovered || coords.length === 1) && (
                <circle
                  cx={c.x}
                  cy={c.y}
                  r={isHovered ? 5 : 4}
                  fill={isLast ? '#3ecf8e' : '#5b9cff'}
                  stroke="#0d1013"
                  strokeWidth="2"
                />
              )}
              <rect
                x={c.x - Math.max(8, innerW / Math.max(series.length, 1) / 2)}
                y={pad.top}
                width={Math.max(16, innerW / Math.max(series.length, 1))}
                height={innerH}
                fill="transparent"
                onMouseEnter={() => setHoverIdx(i)}
              />
            </g>
          )
        })}

        {hovered && (
          <g>
            <line
              x1={hovered.x}
              y1={pad.top}
              x2={hovered.x}
              y2={pad.top + innerH}
              stroke="rgba(91, 156, 255, 0.35)"
              strokeDasharray="2 2"
            />
          </g>
        )}
      </svg>

      {hovered && (
        <div className="chart-tooltip">
          <span>{hovered.pt.label} UTC</span>
          <strong>{hovered.pt.active_users} active users</strong>
        </div>
      )}
    </div>
  )
}

const USAGE_SERIES = [
  { key: 'searches', label: 'Searches', color: '#5b9cff' },
  { key: 'streams_started', label: 'Streams Started', color: '#8f1f2b' },
  { key: 'streams_completed', label: 'Streams Completed', color: '#3ecf8e' },
]

export function UsageActivityChart({ series = [], loading = false }) {
  const [enabled, setEnabled] = useState({
    searches: true,
    streams_started: true,
    streams_completed: true,
  })
  const [hoverIdx, setHoverIdx] = useState(null)

  const toggleSeries = (key) => {
    setEnabled((prev) => {
      const next = { ...prev, [key]: !prev[key] }
      if (!next.searches && !next.streams_started && !next.streams_completed) {
        return prev
      }
      return next
    })
  }

  if (loading && series.length === 0) {
    return <div className="chart-skeleton" />
  }

  if (!series || series.length === 0) {
    return (
      <div className="chart-empty">
        <div className="chart-empty-title">No historical data yet</div>
        <div className="chart-empty-sub">
          Search and stream counters populate automatically as users interact with Cineforge.
        </div>
      </div>
    )
  }

  const activeKeys = USAGE_SERIES.filter((s) => enabled[s.key])
  const W = 640
  const H = 210
  const pad = { top: 18, right: 16, bottom: 28, left: 36 }
  const innerW = W - pad.left - pad.right
  const innerH = H - pad.top - pad.bottom

  let maxVal = 4
  for (const pt of series) {
    for (const s of activeKeys) {
      maxVal = Math.max(maxVal, Number(pt[s.key]) || 0)
    }
  }

  const yTicks = [0, Math.ceil(maxVal / 2), maxVal]
  const labelStep = Math.max(1, Math.ceil(series.length / 6))
  const getX = (i) =>
    pad.left + (series.length === 1 ? innerW / 2 : (i / (series.length - 1)) * innerW)
  const getY = (val) => pad.top + innerH - ((Number(val) || 0) / maxVal) * innerH

  const hoveredPt = hoverIdx !== null && series[hoverIdx] ? series[hoverIdx] : null

  return (
    <div>
      <div className="series-toggles">
        {USAGE_SERIES.map((s) => (
          <button
            key={s.key}
            type="button"
            className={`series-pill ${enabled[s.key] ? 'is-on' : 'is-off'}`}
            onClick={() => toggleSeries(s.key)}
            aria-pressed={enabled[s.key]}
          >
            <span className="series-dot" style={{ backgroundColor: s.color }} />
            <span>{s.label}</span>
          </button>
        ))}
      </div>

      <div className="chart-wrap">
        <svg
          viewBox={`0 0 ${W} ${H}`}
          className="chart-svg"
          role="img"
          aria-label="Usage activity over time"
          onMouseLeave={() => setHoverIdx(null)}
        >
          {yTicks.map((tick, idx) => {
            const y = getY(tick)
            return (
              <g key={idx}>
                <line
                  x1={pad.left}
                  y1={y}
                  x2={W - pad.right}
                  y2={y}
                  stroke="rgba(255,255,255,0.06)"
                  strokeDasharray="3 3"
                />
                <text
                  x={pad.left - 8}
                  y={y + 4}
                  textAnchor="end"
                  fill="rgba(255,255,255,0.45)"
                  fontSize="10"
                >
                  {tick}
                </text>
              </g>
            )
          })}

          {activeKeys.map((s) => {
            const d = series
              .map((pt, i) => `${i === 0 ? 'M' : 'L'} ${getX(i).toFixed(1)} ${getY(pt[s.key]).toFixed(1)}`)
              .join(' ')
            return (
              <g key={s.key}>
                {series.length > 1 && (
                  <path
                    d={d}
                    fill="none"
                    stroke={s.color}
                    strokeWidth="2"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                )}
                {series.map((pt, i) =>
                  series.length === 1 || hoverIdx === i ? (
                    <circle
                      key={i}
                      cx={getX(i)}
                      cy={getY(pt[s.key])}
                      r="4"
                      fill={s.color}
                      stroke="#0d1013"
                      strokeWidth="1.5"
                    />
                  ) : null
                )}
              </g>
            )
          })}

          {series.map((pt, i) => {
            const x = getX(i)
            const showXLabel = i === 0 || i === series.length - 1 || i % labelStep === 0
            return (
              <g key={pt.bucket || i}>
                {showXLabel && (
                  <text
                    x={x}
                    y={H - 8}
                    textAnchor="middle"
                    fill="rgba(255,255,255,0.45)"
                    fontSize="10"
                  >
                    {pt.label}
                  </text>
                )}
                <rect
                  x={x - Math.max(8, innerW / Math.max(series.length, 1) / 2)}
                  y={pad.top}
                  width={Math.max(16, innerW / Math.max(series.length, 1))}
                  height={innerH}
                  fill="transparent"
                  onMouseEnter={() => setHoverIdx(i)}
                />
              </g>
            )
          })}
        </svg>

        {hoveredPt && (
          <div className="chart-tooltip">
            <span>{hoveredPt.label} UTC</span>
            {activeKeys.map((s) => (
              <span key={s.key} style={{ color: s.color }}>
                {s.label}: <strong>{hoveredPt[s.key] ?? 0}</strong>
              </span>
            ))}
          </div>
        )}
      </div>
    </div>
  )
}

export function ActivityBreakdownChart({ breakdown, loading = false }) {
  if (loading && !breakdown) {
    return <div className="chart-skeleton" />
  }

  const items = [
    { key: 'watching', label: 'Watching', value: breakdown?.watching || 0, color: '#8f1f2b' },
    { key: 'searching', label: 'Searching', value: breakdown?.searching || 0, color: '#5b9cff' },
    { key: 'browsing', label: 'Browsing', value: breakdown?.browsing || 0, color: '#3ecf8e' },
    {
      key: 'offline_stale',
      label: 'Offline / Stale',
      value: breakdown?.offline_stale || 0,
      color: '#69717a',
    },
  ]

  const total = items.reduce((acc, item) => acc + item.value, 0)

  if (total === 0) {
    return (
      <div className="chart-empty">
        <div className="chart-empty-title">No presence records yet</div>
        <div className="chart-empty-sub">
          Activity breakdown appears once desktop clients send heartbeats.
        </div>
      </div>
    )
  }

  // Build SVG donut segments
  const radius = 44
  const circumference = 2 * Math.PI * radius
  let cumulative = 0

  return (
    <div className="breakdown-layout">
      <div className="donut-wrap">
        <svg viewBox="0 0 120 120" width="120" height="120" aria-label="User activity breakdown">
          <circle
            cx="60"
            cy="60"
            r={radius}
            fill="none"
            stroke="rgba(255,255,255,0.06)"
            strokeWidth="12"
          />
          {items.map((item) => {
            if (item.value === 0) return null
            const frac = item.value / total
            const dash = frac * circumference
            const offset = -(cumulative * circumference)
            cumulative += frac
            return (
              <circle
                key={item.key}
                cx="60"
                cy="60"
                r={radius}
                fill="none"
                stroke={item.color}
                strokeWidth="12"
                strokeDasharray={`${dash} ${circumference}`}
                strokeDashoffset={offset}
                transform="rotate(-90 60 60)"
              />
            )
          })}
          <text x="60" y="57" textAnchor="middle" fill="#f8fafc" fontSize="18" fontWeight="800">
            {total}
          </text>
          <text x="60" y="72" textAnchor="middle" fill="rgba(255,255,255,0.5)" fontSize="9.5">
            TRACKED
          </text>
        </svg>
      </div>

      <div className="breakdown-bars">
        {items.map((item) => {
          const pct = Math.round((item.value / total) * 100)
          return (
            <div key={item.key} className="breakdown-row">
              <div className="breakdown-row-head">
                <span className="breakdown-label">
                  <span className="series-dot" style={{ backgroundColor: item.color }} />
                  {item.label}
                </span>
                <span className="breakdown-val">
                  {item.value} <span className="muted">({pct}%)</span>
                </span>
              </div>
              <div className="breakdown-track">
                <div
                  className="breakdown-fill"
                  style={{ width: `${pct}%`, backgroundColor: item.color }}
                />
              </div>
            </div>
          )
        })}
      </div>
    </div>
  )
}
