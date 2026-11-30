import React, { useEffect, useState, useMemo } from 'react'
import { Loader2, AlertTriangle, Lightbulb } from 'lucide-react'
import { getMovieTriviaList } from '../utils/movieTrivia'
import { parseMovieMetadata } from '../utils/helpers'

export default function DeliveryModal({ candidate, movieGroup, error, onClose, onTryAnother }) {
  const [elapsedTime, setElapsedTime] = useState(0)
  const [triviaIndex, setTriviaIndex] = useState(0)

  const displayTitle =
    movieGroup?.metadata?.title ||
    movieGroup?.title ||
    parseMovieMetadata(candidate?.title || '').cleanTitle ||
    candidate?.title ||
    'Movie'
  const movieOverview = movieGroup?.metadata?.overview || ''

  const triviaList = useMemo(() => {
    return getMovieTriviaList(displayTitle, movieOverview)
  }, [displayTitle, movieOverview])

  // Timer
  useEffect(() => {
    const timer = setInterval(() => {
      setElapsedTime((prev) => prev + 1)
    }, 1000)
    return () => clearInterval(timer)
  }, [])

  // Rotate trivia every 3.2 seconds
  useEffect(() => {
    if (!triviaList || triviaList.length <= 1) return
    const triviaTimer = setInterval(() => {
      setTriviaIndex((prev) => (prev + 1) % triviaList.length)
    }, 3200)
    return () => clearInterval(triviaTimer)
  }, [triviaList])

  const currentFact = triviaList && triviaList.length > 0 ? triviaList[triviaIndex % triviaList.length] : ''

  return (
    <div className="delivery-modal-backdrop" onClick={onClose} role="dialog" aria-modal="true">
      <div className="delivery-modal-card" onClick={(e) => e.stopPropagation()}>
        {/* Header */}
        <div className="delivery-modal-header">
          <div className="delivery-ring-glow">
            <Loader2 size={36} className="animate-spin text-ember" />
          </div>
          <h3 className="delivery-modal-title">Preparing Playback</h3>
          <p className="delivery-modal-subtitle">
            Getting your video ready to play...
          </p>
        </div>

        {/* Selected Title Card */}
        <div className="delivery-movie-box">
          <h4 className="delivery-movie-title">{displayTitle}</h4>
        </div>

        {/* Progress Bar */}
        <div className="delivery-progress-wrap">
          <div className="delivery-progress-bar">
            <div
              className="delivery-progress-fill"
              style={{ width: `${Math.min(94, 25 + elapsedTime * 22)}%` }}
            />
          </div>
          <div className="delivery-status-row">
            <span className="delivery-status-label">
              {elapsedTime < 2
                ? 'Finding the file...'
                : elapsedTime < 4
                ? 'Preparing playback...'
                : 'Starting the player...'}
            </span>
            <span className="delivery-timer-label">{elapsedTime}s</span>
          </div>
        </div>

        {/* Did You Know? Trivia Card */}
        {!error && (
          <div className="delivery-trivia-card">
            <div className="delivery-trivia-icon">
              <Lightbulb size={16} className="text-amber" />
            </div>
            <div className="delivery-trivia-content">
              <strong className="delivery-trivia-heading">Did You Know?</strong>
              <p className="delivery-trivia-text">{currentFact}</p>
            </div>
          </div>
        )}

        {/* Error Box */}
        {error && (
          <div className="delivery-error-box">
            <AlertTriangle size={20} className="text-danger" />
            <div className="delivery-error-content">
              <strong>Stream generation failed</strong>
              <p>This stream isn&apos;t available right now. Try another stream.</p>
            </div>
            <div className="delivery-error-actions">
              <button type="button" className="btn btn-secondary btn-sm" onClick={onClose}>
                Cancel
              </button>
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={onTryAnother || onClose}
              >
                Try another stream
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
