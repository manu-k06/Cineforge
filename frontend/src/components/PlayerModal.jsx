import React from 'react'
import WatchPage from './WatchPage'

export default function PlayerModal({ delivery, onClose }) {
  if (!delivery) return null
  return <WatchPage delivery={delivery} onBack={onClose} />
}
