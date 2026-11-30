<!-- Mises en garde d'une édition de tiers : provisoire, brouillons exclus, avertissements et lignes sans tiers du serveur. -->
<script lang="ts">
	import type { EnteteEditionTiers } from '#lib/api/editions-tiers.ts';
	import { messageBrouillonsExclus } from '#lib/editions-affichage.ts';
	import { messageAvertissementTiers, messageLignesSansTiers } from '#lib/editions-tiers.ts';
	import { traduire } from '#lib/i18n/index.ts';
	import '#lib/styles/editions.css';

	let { edition, incomplete }: { edition: EnteteEditionTiers; incomplete: boolean } = $props();
	const exclus = $derived(messageBrouillonsExclus(edition.brouillons_exclus));
	const sansTiers = $derived(messageLignesSansTiers(edition.lignes_collectives_sans_tiers));
</script>

{#if edition.mode === 'provisoire'}
	<div class="message message-avertissement" role="status">
		<p>
			Édition <strong>provisoire</strong> : elle inclut le brouillard équilibré (écritures non validées,
			sans numéro de pièce). Elle n’a aucune valeur comptable définitive.
		</p>
	</div>
{/if}
{#if exclus !== null}
	<div class="message message-avertissement" role="alert"><p>{exclus}</p></div>
{/if}
{#each edition.avertissements as a (a.code)}
	<div class="message message-avertissement" role="status">
		<p>{messageAvertissementTiers(a)}</p>
	</div>
{/each}
{#if sansTiers !== null}
	<div class="message message-avertissement" role="status"><p>{sansTiers}</p></div>
{/if}
{#if incomplete}
	<div class="message message-avertissement" role="status">
		<p>{traduire('edition_tiers.incomplete')}</p>
	</div>
{/if}
