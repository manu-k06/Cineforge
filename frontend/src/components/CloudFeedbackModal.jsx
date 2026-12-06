import React, { useEffect, useState } from 'react'
import { X, MessageSquare, HeartHandshake, Loader2, CheckCircle2 } from 'lucide-react'
import CustomSelect from './CustomSelect'
import {
  fetchMyDonations,
  isCloudApiConfigured,
  submitMySuggestion,
} from '../services/cloudApi'

const DONATIONS_ENABLED = import.meta.env.VITE_ENABLE_DONATIONS === 'true'

const CATEGORY_OPTIONS = [
  { value: 'feature', label: 'Feature Request' },
  { value: 'bug', label: 'Bug Report' },
  { value: 'content', label: 'Catalog / Metadata' },
  { value: 'other', label: 'Other' },
]

export default function CloudFeedbackModal({ isOpen, onClose, initialTab = 'suggestions' }) {
  const [tab, setTab] = useState(initialTab)
  const [donations, setDonations] = useState([])
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState('')
  const [submittedNotice, setSubmittedNotice] = useState('')

  const [category, setCategory] = useState('feature')
  const [title, setTitle] = useState('')
  const [description, setDescription] = useState('')
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    setTab(initialTab)
  }, [initialTab])

  useEffect(() => {
    if (!isOpen) {
      setSubmittedNotice('')
      setError('')
      return
    }
    if (!isCloudApiConfigured || !DONATIONS_ENABLED) return
    setLoading(true)
    setError('')
    fetchMyDonations()
      .then((dRes) => {
        setDonations(dRes?.donations || [])
      })
      .catch((err) => setError(err.message))
      .finally(() => setLoading(false))
  }, [isOpen])

  if (!isOpen) return null

  const handleSubmit = async (e) => {
    e.preventDefault()
    setSubmitting(true)
    setError('')
    setSubmittedNotice('')
    try {
      await submitMySuggestion({ category, title, description })
      setTitle('')
      setDescription('')
      setSubmittedNotice('Thanks — your suggestion was sent.')
    } catch (err) {
      setError(err.message)
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div className="delivery-modal-backdrop" onClick={onClose}>
      <div className="dmca-modal-content" onClick={(e) => e.stopPropagation()} style={{ maxWidth: 560 }}>
        <div className="dmca-modal-header">
          <div className="dmca-modal-title">
            {tab === 'donations' ? <HeartHandshake size={18} /> : <MessageSquare size={18} />}
            <h3>{tab === 'donations' ? 'Donation History' : 'Suggestions & Feedback'}</h3>
          </div>
          <button type="button" className="dmca-modal-close" onClick={onClose} aria-label="Close">
            <X size={18} />
          </button>
        </div>

        <div className="dmca-modal-body" style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
          <div style={{ display: 'flex', gap: 8 }}>
            <button
              type="button"
              className={`btn btn-sm ${tab === 'suggestions' ? 'btn-primary' : 'btn-secondary'}`}
              onClick={() => setTab('suggestions')}
            >
              Suggestions
            </button>
            <button
              type="button"
              className={`btn btn-sm ${tab === 'donations' ? 'btn-primary' : 'btn-secondary'}`}
              onClick={() => setTab('donations')}
            >
              Donations
            </button>
          </div>

          {!isCloudApiConfigured ? (
            <p style={{ color: 'rgba(255,255,255,0.65)', margin: 0 }}>
              Cloud services are not configured in this environment.
            </p>
          ) : loading ? (
            <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
              <Loader2 size={16} className="animate-spin" />
              <span>Loading...</span>
            </div>
          ) : (
            <>
              {error && (
                <div style={{ color: '#ff8e94', fontSize: '0.86rem' }}>{error}</div>
              )}

              {tab === 'suggestions' && (
                <>
                  <form onSubmit={handleSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
                    <CustomSelect
                      ariaLabel="Feedback category"
                      value={category}
                      onChange={setCategory}
                      options={CATEGORY_OPTIONS}
                    />
                    <input
                      type="text"
                      placeholder="Short summary"
                      value={title}
                      onChange={(e) => {
                        setTitle(e.target.value)
                        if (submittedNotice) setSubmittedNotice('')
                      }}
                      required
                      minLength={3}
                      maxLength={160}
                      style={{
                        padding: '8px 10px',
                        borderRadius: 8,
                        background: 'rgba(255,255,255,0.06)',
                        border: '1px solid rgba(255,255,255,0.12)',
                        color: '#fff',
                      }}
                    />
                    <textarea
                      placeholder="Describe your suggestion..."
                      value={description}
                      onChange={(e) => {
                        setDescription(e.target.value)
                        if (submittedNotice) setSubmittedNotice('')
                      }}
                      required
                      minLength={5}
                      maxLength={2000}
                      rows={3}
                      style={{
                        padding: '8px 10px',
                        borderRadius: 8,
                        background: 'rgba(255,255,255,0.06)',
                        border: '1px solid rgba(255,255,255,0.12)',
                        color: '#fff',
                        resize: 'vertical',
                      }}
                    />
                    <button type="submit" className="btn btn-primary btn-sm" disabled={submitting}>
                      {submitting ? 'Submitting...' : 'Submit Suggestion'}
                    </button>
                  </form>

                  {submittedNotice && (
                    <div
                      role="status"
                      style={{
                        display: 'flex',
                        alignItems: 'center',
                        gap: 8,
                        padding: '10px 12px',
                        borderRadius: 8,
                        background: 'rgba(16, 185, 129, 0.12)',
                        border: '1px solid rgba(16, 185, 129, 0.28)',
                        color: '#a7f3d0',
                        fontSize: '0.86rem',
                      }}
                    >
                      <CheckCircle2 size={16} aria-hidden="true" />
                      <span>{submittedNotice}</span>
                    </div>
                  )}
                </>
              )}

              {tab === 'donations' && (
                !DONATIONS_ENABLED ? (
                  <div
                    style={{
                      padding: '24px 18px',
                      borderRadius: 12,
                      background: 'rgba(255,255,255,0.03)',
                      border: '1px solid rgba(255,255,255,0.08)',
                      textAlign: 'center',
                      display: 'flex',
                      flexDirection: 'column',
                      alignItems: 'center',
                      gap: 10,
                    }}
                  >
                    <div
                      style={{
                        width: 40,
                        height: 40,
                        borderRadius: '50%',
                        background: 'rgba(201, 74, 79, 0.14)',
                        border: '1px solid rgba(201, 74, 79, 0.32)',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        color: '#e5a1a4',
                      }}
                    >
                      <HeartHandshake size={18} />
                    </div>
                    <div style={{ fontWeight: 700, fontSize: '0.96rem', color: '#f3f5f8' }}>
                      Donations coming soon
                    </div>
                    <p
                      style={{
                        margin: 0,
                        maxWidth: 340,
                        fontSize: '0.84rem',
                        lineHeight: 1.5,
                        color: 'rgba(255,255,255,0.64)',
                      }}
                    >
                      Ways to support Cineforge will be available here soon. Thank you for watching with us.
                    </p>
                  </div>
                ) : (
                  <div style={{ display: 'flex', flexDirection: 'column', gap: 8, maxHeight: 260, overflowY: 'auto' }}>
                    {donations.length === 0 ? (
                      <span style={{ color: 'rgba(255,255,255,0.55)', fontSize: '0.85rem' }}>
                        No donation records found for your account.
                      </span>
                    ) : (
                      donations.map((d) => (
                        <div
                          key={d.id}
                          style={{
                            padding: '10px 12px',
                            borderRadius: 8,
                            background: 'rgba(255,255,255,0.04)',
                            border: '1px solid rgba(255,255,255,0.08)',
                            display: 'flex',
                            justifyContent: 'space-between',
                            alignItems: 'center',
                          }}
                        >
                          <div>
                            <strong>
                              {(d.amount_cents / 100).toFixed(2)} {d.currency}
                            </strong>
                            <div style={{ fontSize: '0.78rem', color: 'rgba(255,255,255,0.55)' }}>
                              Ref: {d.provider_reference} · {new Date(d.donated_at).toLocaleDateString()}
                            </div>
                          </div>
                          <span style={{ fontSize: '0.75rem', textTransform: 'uppercase', color: '#8ef0a7' }}>
                            {d.status}
                          </span>
                        </div>
                      ))
                    )}
                  </div>
                )
              )}
            </>
          )}
        </div>
      </div>
    </div>
  )
}
