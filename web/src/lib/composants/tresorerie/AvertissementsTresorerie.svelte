<!--
	Avertissements du serveur sur un compte de trésorerie ou un arrêté de caisse : affichés tels que le
	serveur les calcule (solde créditeur, plafond dépassé, écart sans compte désigné…). Jamais un
	blocage : une écriture reste validable. Aucune valeur n'est recalculée ici.
-->
<script lang="ts">
	import type { AvertissementTresorerie } from '#lib/api/tresorerie.ts';
	import type { Regional } from '#lib/regional.ts';
	import { messageAvertissementTresorerie } from '#lib/tresorerie.ts';

	interface Props {
		avertissements: readonly AvertissementTresorerie[];
		regional: Regional;
		/** Numéro du compte comptable, pour les messages qui le citent. */
		numero?: string;
	}

	let { avertissements, regional, numero }: Props = $props();
</script>

{#if avertissements.length > 0}
	<ul class="avertissements">
		{#each avertissements as a, i (`${a.code}:${a.compte ?? ''}:${i}`)}
			<li class="message message-avertissement" role="status">
				<p>{messageAvertissementTresorerie(a, regional, numero)}</p>
			</li>
		{/each}
	</ul>
{/if}

<style>
	.avertissements {
		list-style: none;
		margin: var(--espace-2) 0;
		padding: 0;
	}
</style>
