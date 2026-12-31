// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

import { createContentLoader } from 'vitepress'

export default createContentLoader(['blog/*.md', 'zh/blog/*.md'], {
  transform(pages) {
    const posts = pages.filter(page => !page.url.endsWith('/'))
    const dates = new Map(posts.map(({ url, frontmatter }) => [url, frontmatter.date]))
    return posts.map(({ url, frontmatter }) => {
      const { title, date, description } = frontmatter
      const translation = url.startsWith('/zh/') ? url.slice(3) : '/zh' + url
      if (!title || !description || typeof date !== 'string' || !/^\d{4}-\d{2}-\d{2}$/.test(date)) {
        throw new Error(`${url} requires title, description and a quoted YYYY-MM-DD date`)
      }
      if (dates.get(translation) !== date) {
        throw new Error(`${translation} must exist with the same date as ${url}`)
      }
      return { url, title, date, description }
    }).sort((a, b) => b.date.localeCompare(a.date) || a.url.localeCompare(b.url))
  }
})
