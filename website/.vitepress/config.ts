// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

import { defineConfig, type DefaultTheme } from 'vitepress'
import chinese from '../zh/labels.json'

const repo = 'https://github.com/octog/octog'
const base = process.env.OCTOG_SITE_BASE || '/'

function navigation(zh: boolean): DefaultTheme.Config {
  const root = zh ? '/zh/' : '/'
  type Label = keyof typeof chinese
  const label = (key: Label) => zh ? chinese[key] : key
  const guide = (slug: string, name: Label) => ({
    text: label(name),
    link: root + 'guide/' + slug
  })

  const start = guide('getting-started', 'Getting Started')
  const features = guide('features', 'Features')
  const architecture = guide('architecture', 'Architecture')
  const plugins = guide('plugins', 'Plugins')
  const cli = guide('cli-reference', 'CLI Reference')
  const blog = { text: label('Blog'), link: root + 'blog/' }

  return {
    nav: [
      { text: label('Home'), link: root },
      start, features, architecture, plugins, cli,
      { ...blog, activeMatch: '^' + blog.link },
      { text: 'GitHub', link: repo }
    ],
    sidebar: {
      [root + 'guide/']: [
        {
          text: label('Getting Started'),
          items: [
            { ...start, text: label('Quick Start') },
            guide('installation', 'Installation'),
            guide('configuration', 'Configuration')
          ]
        },
        {
          text: label('Features'),
          items: [{ ...features, text: label('Core Features') }, architecture, cli]
        },
        {
          text: label('Development'),
          items: [
            { ...plugins, text: label('Plugin Development') },
            guide('building', 'Building from Source'),
            guide('contributing', 'Contributing')
          ]
        },
        {
          text: label('Reference'),
          items: [guide('documentation', 'All Documentation'), blog]
        }
      ]
    },
    editLink: {
      pattern: repo + '/edit/main/website/:path',
      text: label('Edit this page on GitHub')
    },
    docFooter: { prev: label('Previous'), next: label('Next') },
    footer: {
      message: label('Released under the Apache 2.0 License.'),
      copyright: label('Copyright © 2026 octog Authors')
    }
  }
}

export default defineConfig({
  title: 'octog',
  description: 'A native Rust runtime for personal AI agents.',
  base,
  cleanUrls: true,
  srcExclude: ['README*.md'],
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: base + 'octog.svg' }],
    ['meta', { name: 'theme-color', content: '#2d3748' }],
    ['meta', { property: 'og:image', content: 'https://octog.github.io' + base + 'octog-avatar.png' }]
  ],
  transformHead({ pageData, title, description }) {
    return [
      ['meta', { property: 'og:type', content: pageData.frontmatter.date ? 'article' : 'website' }],
      ['meta', { property: 'og:title', content: title }],
      ['meta', { property: 'og:description', content: description }]
    ]
  },
  locales: {
    root: { label: 'English', lang: 'en-US', themeConfig: navigation(false) },
    zh: {
      label: chinese.Chinese,
      lang: 'zh-CN',
      description: chinese.Description,
      themeConfig: {
        ...navigation(true),
        outline: { label: chinese['On this page'] },
        returnToTopLabel: chinese['Return to top'],
        sidebarMenuLabel: chinese.Menu,
        darkModeSwitchLabel: chinese.Appearance,
        lightModeSwitchTitle: chinese['Switch to light theme'],
        darkModeSwitchTitle: chinese['Switch to dark theme'],
        langMenuLabel: chinese['Change language'],
        skipToContentLabel: chinese['Skip to content']
      }
    }
  },
  themeConfig: {
    siteTitle: false,
    logo: {
      light: '/octog-github-horizontal.svg',
      dark: '/octog-github-horizontal-dark.svg',
      alt: 'octog'
    },
    socialLinks: [{ icon: 'github', link: repo }],
    search: {
      provider: 'local',
      options: {
        miniSearch: {
          options: {
            // Index words inside Chinese sentences as well as punctuation-delimited terms.
            tokenize: (text) => {
              if (!Intl.Segmenter) return text.match(/[\p{L}\p{N}_]+/gu) || []
              const words = new Intl.Segmenter('zh', { granularity: 'word' })
              return Array.from(words.segment(text)).filter(word => word.isWordLike).map(word => word.segment)
            }
          }
        },
        locales: {
          zh: {
            translations: {
              button: { buttonText: chinese.Search, buttonAriaLabel: chinese.Search },
              modal: {
                displayDetails: chinese['Display details'],
                resetButtonTitle: chinese['Clear search'],
                backButtonTitle: chinese.Back,
                noResultsText: chinese['No results found'],
                footer: { selectText: chinese.Select, navigateText: chinese.Navigate, closeText: chinese.Close }
              }
            }
          }
        }
      }
    }
  }
})
