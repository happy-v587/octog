<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

<script setup>
import DefaultTheme from 'vitepress/theme'
import chinese from '../../zh/labels.json'
import { useData, withBase } from 'vitepress'

const { frontmatter, lang } = useData()
</script>

<template>
  <DefaultTheme.Layout>
    <template #home-hero-image>
      <a class="image-src logo-stack" href="https://github.com/octog/octog" aria-label="octog on GitHub">
        <img :src="withBase('/octog.svg')" alt="" width="256" height="256" />
        <strong>octog</strong>
        <span>github.com/octog/octog</span>
      </a>
    </template>
    <template #doc-before>
      <div v-if="frontmatter.date" class="byline">
        <a :href="withBase(lang === 'zh-CN' ? '/zh/blog/' : '/blog/')">
          ← {{ lang === 'zh-CN' ? chinese.Blog : 'Blog' }}
        </a>
        <time :datetime="frontmatter.date">{{ frontmatter.date }}</time>
      </div>
    </template>
  </DefaultTheme.Layout>
</template>

<style scoped>
.logo-stack {
  width: 179px;
  aspect-ratio: 298 / 320;
  container-type: inline-size;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  color: #0f3138;
}

@media (min-width: 640px) { .logo-stack { width: 238px; } }
@media (min-width: 960px) { .logo-stack { width: 298px; } }

.dark .logo-stack { color: #fdfaf4; }
.logo-stack img { width: 96%; margin: -9% auto -5%; }
.logo-stack strong { font: 900 18cqw/1.1 'Helvetica Neue', sans-serif; letter-spacing: -.04em; }
.logo-stack span { font-size: 5cqw; line-height: 1.6; }

.byline {
  display: flex;
  justify-content: space-between;
  margin-bottom: 20px;
  color: var(--vp-c-text-2);
  font-size: 14px;
}

.byline a:hover { text-decoration: underline; }
</style>
